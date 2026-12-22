// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Stateless Topics & Cross-Team Pulse sub-pattern for M1Tracker. */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import { PILL_NEUTRAL, semanticPillStyle } from "./helpers.ts";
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
import {
  editorWrapStyle,
  filteredSectionHeading,
  matchesTopicQuestion,
} from "./view-helpers.ts";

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

function topicCardText(
  num: number,
  role: string,
  liveMd: string,
  snaps: readonly TopicSnapshotRow[],
): string {
  const snap = snaps.find((r) => r.number === num);
  const count = snap !== undefined ? snap.commentCount : 0;
  const tag = liveMd.includes(`**top/${num}**`)
    ? `live · ${count} comments`
    : snap !== undefined
    ? `snapshot · ${count} comments`
    : "pending sync";
  const detail = snap !== undefined
    ? `${snap.title !== "" ? `${snap.title} — ` : ""}${role}${
      snap.bodySnippet !== "" ? ` — ${snap.bodySnippet}` : ""
    }`
    : role;
  return `[${tag}] ${detail}`;
}

export const TopicsView = pattern((s: PatternState<TopicsViewInput>) => {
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
            <span
              style={semanticPillStyle(s.topicsLive ? "green" : "orange")}
            >
              {s.topicsLive
                ? `Live Watershed Topics board · rev ${s.boardRevision}`
                : "Watershed Topics board not bound yet"}
            </span>
            <span style={PILL_NEUTRAL}>
              Synced snapshot · rev {s.snapshotRevision}
            </span>
            <cf-text variant="body-compact" tone="muted">
              {s.trackedTopics.length} tracked · {s.topicQuestions.length}{" "}
              questions
              {!s.topicsLive
                ? ` · Bind with ${WATERSHED_TOPICS_BOARD_ADDRESS}`
                : ""}
            </cf-text>
          </cf-hstack>
        </cf-card>

        <div style={editorWrapStyle(s.liveTopicsMarkdown !== "")}>
          <cf-card>
            <cf-vstack gap="2" style="padding:14px;">
              <cf-heading level={2} noMargin>
                Live Watershed Topics Rollups (rev {s.boardRevision})
              </cf-heading>
              <cf-markdown content={s.liveTopicsMarkdown} />
            </cf-vstack>
          </cf-card>
        </div>

        <div
          style={editorWrapStyle(
            s.topicsLive && s.boardRevision > s.snapshotRevision,
          )}
        >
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
        </div>

        <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(320px,1fr));gap:12px;">
          {s.trackedTopics
            .filter((entry) =>
              s.needle === "" ||
              `top/${entry.number} ${entry.label} ${entry.role}`
                .toLowerCase()
                .includes(s.needle)
            )
            .map((entry) => (
              <cf-card>
                <cf-vstack gap="2" style="padding:14px;">
                  <cf-hstack
                    justify="between"
                    align="center"
                    gap="2"
                    style="flex-wrap:wrap;"
                  >
                    <cf-text style="font-weight:700;">
                      top/{entry.number} · {entry.label}
                    </cf-text>
                    <cf-button
                      size="sm"
                      variant="ghost"
                      disabled={!s.canEdit}
                      aria-label={`Remove top/${entry.number}`}
                      onClick={() => s.removeTopic({ number: entry.number })}
                    >
                      Remove
                    </cf-button>
                  </cf-hstack>
                  <cf-text variant="body-compact" tone="muted">
                    {topicCardText(
                      entry.number,
                      entry.role,
                      s.liveTopicsMarkdown,
                      s.topicsSnapshot,
                    )}
                  </cf-text>
                </cf-vstack>
              </cf-card>
            ))}
        </div>

        <cf-card>
          <cf-vstack gap="2" style="padding:14px;">
            <cf-heading level={3} noMargin>
              {filteredSectionHeading(
                "Pinned Cross-Team Questions",
                s.topicQuestions.filter((q) =>
                  matchesTopicQuestion(q, s.needle)
                ).length,
                s.topicQuestions.length,
                "No pinned questions yet.",
                "No pinned questions match the current search.",
              )}
            </cf-heading>
            {s.topicQuestions
              .filter((q) => matchesTopicQuestion(q, s.needle))
              .map((q) => (
                <cf-hstack
                  justify="between"
                  align="center"
                  gap="2"
                  style="padding:8px 10px;border-radius:6px;background-color:#f8fafc;border:1px solid #e5e7eb;flex-wrap:wrap;"
                >
                  <cf-text variant="body-compact" style="flex:1;">
                    top/{q.topicNumber} · {q.question}
                    {q.note !== "" ? ` — ${q.note}` : ""}
                  </cf-text>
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
                    onClick={() => s.toggleTopicQuestion({ id: q.id })}
                  >
                    {q.status === "open" ? "Resolve" : "Reopen"}
                  </cf-button>
                </cf-hstack>
              ))}
          </cf-vstack>
        </cf-card>
      </cf-vstack>
    ),
  };
});
