// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Topics & Cross-Team Pulse tab sub-pattern for M1Tracker. */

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
  parseTopicNumber,
  semanticPillStyle,
  type SemanticTone,
} from "./helpers.ts";
import type {
  AddTopicEvent,
  AddTopicQuestionEvent,
  RemoveTopicEvent,
  ToggleTopicQuestionEvent,
} from "./mutations.ts";
import {
  type TopicQuestionRow,
  type TopicSnapshotRow,
  type TrackedTopicRow,
  WATERSHED_TOPICS_BOARD_ADDRESS,
} from "./types.ts";
import type { CfInputEvent } from "./ui-handlers.ts";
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
  addTopic: Verb<AddTopicEvent>;
  removeTopic: Verb<RemoveTopicEvent>;
  addTopicQuestion: Verb<AddTopicQuestionEvent>;
  toggleTopicQuestion: Verb<ToggleTopicQuestionEvent>;
  topicNumDraft: PerSession<Default<string, "">>;
  topicLabelDraft: PerSession<Default<string, "">>;
  topicRoleDraft: PerSession<Default<string, "">>;
  questionTopicDraft: PerSession<Default<string, "4554">>;
  questionTextDraft: PerSession<Default<string, "">>;
  questionNoteDraft: PerSession<Default<string, "">>;
}

const onTopicNum = handler<
  CfInputEvent,
  Pick<TopicsViewInput, "topicNumDraft">
>(
  ({ detail }, s) => {
    s.topicNumDraft = detail.value;
  },
);

const onTopicLabel = handler<
  CfInputEvent,
  Pick<TopicsViewInput, "topicLabelDraft">
>(({ detail }, s) => {
  s.topicLabelDraft = detail.value;
});

const onTopicRole = handler<
  CfInputEvent,
  Pick<TopicsViewInput, "topicRoleDraft">
>(({ detail }, s) => {
  s.topicRoleDraft = detail.value;
});

const onQuestionTopic = handler<
  CfInputEvent,
  Pick<TopicsViewInput, "questionTopicDraft">
>(({ detail }, s) => {
  s.questionTopicDraft = detail.value;
});

const onQuestionText = handler<
  CfInputEvent,
  Pick<TopicsViewInput, "questionTextDraft">
>(({ detail }, s) => {
  s.questionTextDraft = detail.value;
});

const onQuestionNote = handler<
  CfInputEvent,
  Pick<TopicsViewInput, "questionNoteDraft">
>(({ detail }, s) => {
  s.questionNoteDraft = detail.value;
});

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
  const topicQuestions = s.topicQuestions;
  const hasLiveRows = s.liveTopicsMarkdown !== "";
  const topicNumInput = onTopicNum(s);
  const topicLabelInput = onTopicLabel(s);
  const topicRoleInput = onTopicRole(s);
  const questionTopicInput = onQuestionTopic(s);
  const questionTextInput = onQuestionText(s);
  const questionNoteInput = onQuestionNote(s);
  const stale = s.topicsLive && !hasLiveRows &&
    s.boardRevision > s.snapshotRevision;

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
              {s.trackedTopics.length} tracked · {topicQuestions.length}{" "}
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
              style="padding:10px 14px;color:var(--cf-theme-color-warning);"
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
              const liveConnected = false;
              const snapAvailable = snap !== undefined;
              const commentCount = snap !== undefined ? snap.commentCount : 0;
              const titleText = snap !== undefined ? snap.title : "";
              const snippetText = snap !== undefined ? snap.bodySnippet : "";
              return (
                <cf-card>
                  <cf-vstack gap="2" style="padding:14px;">
                    <cf-hstack justify="between" align="center" gap="2">
                      <cf-hstack gap="2" align="center">
                        <cf-badge size="sm" color="primary" variant="outline">
                          top/{entry.number}
                        </cf-badge>
                        <cf-heading level={3} noMargin>
                          {entry.label}
                        </cf-heading>
                      </cf-hstack>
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
                        {s.canEdit && (
                          <cf-button
                            size="sm"
                            variant="ghost"
                            aria-label={`Remove top/${entry.number}`}
                            onClick={() =>
                              s.removeTopic({ number: entry.number })}
                          >
                            Remove
                          </cf-button>
                        )}
                      </cf-hstack>
                    </cf-hstack>
                    {titleText !== "" && (
                      <cf-text variant="body-large" style="font-weight:600;">
                        {titleText}
                      </cf-text>
                    )}
                    {entry.role !== "" && (
                      <cf-text variant="body-compact" tone="muted">
                        {entry.role}
                      </cf-text>
                    )}
                    {snippetText !== "" && (
                      <cf-text variant="body-compact">
                        {snippetText}
                      </cf-text>
                    )}
                  </cf-vstack>
                </cf-card>
              );
            })}
        </div>

        <cf-card>
          <cf-vstack gap="3" style="padding:14px;">
            <cf-heading level={3} noMargin>
              Pinned Cross-Team Questions ({topicQuestions.filter((q) =>
                matchesTopicQuestion(q, s.needle)
              ).length})
            </cf-heading>
            {topicQuestions.length === 0
              ? <cf-text tone="muted">No pinned questions yet.</cf-text>
              : topicQuestions.filter((q) => matchesTopicQuestion(q, s.needle))
                  .length === 0
              ? (
                <cf-text tone="muted">
                  No pinned questions match the current search.
                </cf-text>
              )
              : (
                <cf-vstack gap="2">
                  {topicQuestions
                    .filter((q) => matchesTopicQuestion(q, s.needle))
                    .map((q) => (
                      <div style="padding:8px 10px;border-radius:6px;background-color:var(--cf-theme-color-surface-hover);border:1px solid var(--cf-theme-color-border);">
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
                            {q.note !== "" && (
                              <cf-text variant="caption" tone="muted">
                                {q.note}
                              </cf-text>
                            )}
                          </cf-vstack>
                          <cf-hstack gap="2" align="center">
                            <span
                              style={semanticPillStyle(
                                q.status === "open" ? "red" : "green",
                              )}
                            >
                              {q.status}
                            </span>
                            {s.canEdit && (
                              <cf-button
                                size="sm"
                                variant="ghost"
                                aria-label={`Toggle question ${q.id}`}
                                onClick={() =>
                                  s.toggleTopicQuestion({ id: q.id })}
                              >
                                {q.status === "open" ? "Resolve" : "Reopen"}
                              </cf-button>
                            )}
                          </cf-hstack>
                        </cf-hstack>
                      </div>
                    ))}
                </cf-vstack>
              )}
          </cf-vstack>
        </cf-card>

        {s.canEdit && (
          <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(300px,1fr));gap:12px;">
            <cf-card>
              <cf-vstack gap="2" style="padding:14px;">
                <cf-heading level={3} noMargin>
                  Track Another Topic
                </cf-heading>
                <cf-input
                  aria-label="Topic number"
                  placeholder="4271 or top/4554"
                  value={s.topicNumDraft}
                  oncf-input={topicNumInput}
                />
                <cf-input
                  aria-label="Topic label"
                  placeholder="Short label"
                  value={s.topicLabelDraft}
                  oncf-input={topicLabelInput}
                />
                <cf-input
                  aria-label="Topic role"
                  placeholder="What this tracks..."
                  value={s.topicRoleDraft}
                  oncf-input={topicRoleInput}
                />
                <cf-button
                  size="sm"
                  variant="solid"
                  color="primary"
                  aria-label="Track topic"
                  onClick={() =>
                    s.addTopic({
                      number: parseTopicNumber(s.topicNumDraft) ?? 0,
                      label: s.topicLabelDraft,
                      role: s.topicRoleDraft,
                    })}
                >
                  Track Topic
                </cf-button>
              </cf-vstack>
            </cf-card>
            <cf-card>
              <cf-vstack gap="2" style="padding:14px;">
                <cf-heading level={3} noMargin>Pin Open Question</cf-heading>
                <cf-input
                  aria-label="Question topic number"
                  placeholder="Topic number (e.g. 4554)"
                  value={s.questionTopicDraft}
                  oncf-input={questionTopicInput}
                />
                <cf-input
                  aria-label="Question text"
                  placeholder="Open question..."
                  value={s.questionTextDraft}
                  oncf-input={questionTextInput}
                />
                <cf-input
                  aria-label="Question context note"
                  placeholder="Context note..."
                  value={s.questionNoteDraft}
                  oncf-input={questionNoteInput}
                />
                <cf-button
                  size="sm"
                  variant="solid"
                  color="primary"
                  aria-label="Pin question"
                  onClick={() =>
                    s.addTopicQuestion({
                      topicNumber: parseTopicNumber(s.questionTopicDraft) ?? 0,
                      question: s.questionTextDraft,
                      note: s.questionNoteDraft,
                    })}
                >
                  Pin Question
                </cf-button>
              </cf-vstack>
            </cf-card>
          </div>
        )}
      </cf-vstack>
    ),
  };
});
