// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Actionable PR Pipeline tab sub-pattern for M1Tracker. */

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
  astraVerdictLabel,
  checkRollupPillStyle,
  formatIsoDay,
  isSafeHttpUrl,
  parsePriorityLevel,
  parseTrackId,
  semanticPillStyle,
  type SemanticTone,
  trackShortLabel,
} from "./helpers.ts";
import type { AnnotatePrEvent, RemoveWatchedPrEvent } from "./mutations.ts";
import {
  classifyPrBucketFromScalars,
  isAstraVerdictStale,
} from "./pr-readiness.ts";
import type {
  PrAnnotationRow,
  PriorityLevel,
  SnapshotPrRow,
  TrackId,
  WatchedPrRow,
} from "./types.ts";
import type { CfInputEvent, SelectChangeEvent } from "./ui-handlers.ts";
import { findAnnotation } from "./view-helpers.ts";

export interface PrPipelineViewInput {
  githubStoreLive: boolean;
  liveStoreCount: number;
  liveStoreMarkdown: string;
  githubSnapshotPrs: SnapshotPrRow[];
  prAnnotations: PrAnnotationRow[];
  watchedPrs: WatchedPrRow[];
  githubGeneratedAt: string;
  githubSource: string;
  canEdit: boolean;
  trackFilter: string;
  needle: string;
  annotatePr: Verb<AnnotatePrEvent>;
  addWatchedPr: Verb<{ pr: string; track: TrackId; reason: string }>;
  removeWatchedPr: Verb<RemoveWatchedPrEvent>;
  editingPrKey: PerSession<Default<string, "">>;
  draftPrPriority: PerSession<Default<PriorityLevel, "normal">>;
  draftPrNote: PerSession<Default<string, "">>;
  watchPrDraft: PerSession<Default<string, "">>;
  watchTrackDraft: PerSession<Default<TrackId, "overlap">>;
  watchReasonDraft: PerSession<Default<string, "">>;
}

const toggleAnnotator = handler<
  { key: string; priority: PriorityLevel; note: string },
  Pick<PrPipelineViewInput, "editingPrKey" | "draftPrPriority" | "draftPrNote">
>(({ key, priority, note }, s) => {
  if (s.editingPrKey === key) {
    s.editingPrKey = "";
    return;
  }
  s.draftPrPriority = parsePriorityLevel(priority) ?? "normal";
  s.draftPrNote = note;
  s.editingPrKey = key;
});

const onPrPriority = handler<
  SelectChangeEvent,
  Pick<PrPipelineViewInput, "draftPrPriority">
>(({ value }, s) => {
  const parsed = parsePriorityLevel(value);
  if (parsed !== undefined) s.draftPrPriority = parsed;
});

const onPrNote = handler<
  CfInputEvent,
  Pick<PrPipelineViewInput, "draftPrNote">
>(
  ({ detail }, s) => {
    s.draftPrNote = detail.value;
  },
);

const onWatchPr = handler<
  CfInputEvent,
  Pick<PrPipelineViewInput, "watchPrDraft">
>(({ detail }, s) => {
  s.watchPrDraft = detail.value;
});

const onWatchTrack = handler<
  SelectChangeEvent,
  Pick<PrPipelineViewInput, "watchTrackDraft">
>(({ value }, s) => {
  const t = parseTrackId(value);
  if (t !== undefined) s.watchTrackDraft = t;
});

const onWatchReason = handler<
  CfInputEvent,
  Pick<PrPipelineViewInput, "watchReasonDraft">
>(({ detail }, s) => {
  s.watchReasonDraft = detail.value;
});

function rowMatchesFilter(
  row: SnapshotPrRow,
  annotations: readonly PrAnnotationRow[],
  trackFilter: string,
  needle: string,
): boolean {
  if (trackFilter !== "all" && row.track !== trackFilter) return false;
  if (needle === "") return true;
  const note = annotations.find((a) => a.key === row.key)?.note ?? "";
  return `${row.key} ${row.title} ${row.author} ${row.headRefName} ${row.astraSummary} ${note}`
    .toLowerCase()
    .includes(needle);
}

export const PrPipelineView = pattern(
  (s: PatternState<PrPipelineViewInput>, { utcDay }) => {
    const watchedPrs = s.watchedPrs;
    const openAnnotator = toggleAnnotator(s);
    const prPriorityChange = onPrPriority(s);
    const prNoteInput = onPrNote(s);
    const watchPrInput = onWatchPr(s);
    const watchTrackChange = onWatchTrack(s);
    const watchReasonInput = onWatchReason(s);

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
                  style={semanticPillStyle(
                    s.githubStoreLive ? "green" : "neutral",
                  )}
                >
                  {s.githubStoreLive
                    ? `Live cf-github-store bound (${s.liveStoreCount} PRs)`
                    : "No live cf-github-store bound"}
                </span>
                {s.githubGeneratedAt !== "" && (
                  <cf-text variant="body-compact" tone="muted">
                    Snapshot: {s.githubSource || "sync-m1"} ·{" "}
                    {formatIsoDay(s.githubGeneratedAt, utcDay)}
                  </cf-text>
                )}
              </cf-hstack>
              <cf-text variant="body-compact" tone="muted">
                {s.githubSnapshotPrs.length} synced · {watchedPrs.length}{" "}
                watched
              </cf-text>
            </cf-hstack>
          </cf-card>

          {s.githubStoreLive && (
            <cf-card>
              <cf-vstack gap="2" style="padding:14px;">
                <cf-heading level={2} noMargin>
                  Live cf-github-store PRs
                </cf-heading>
                <cf-markdown content={s.liveStoreMarkdown} />
              </cf-vstack>
            </cf-card>
          )}

          <cf-card>
            <cf-vstack gap="3" style="padding:14px;">
              <cf-heading level={2} noMargin>
                Actionable PR Pipeline ({s.githubSnapshotPrs.filter((row) =>
                  rowMatchesFilter(
                    row,
                    s.prAnnotations,
                    s.trackFilter,
                    s.needle,
                  )
                ).length})
              </cf-heading>
              {s.githubSnapshotPrs.length === 0
                ? (
                  <cf-text tone="muted">
                    No synced pull requests loaded yet.
                  </cf-text>
                )
                : s.githubSnapshotPrs.filter((row) =>
                    rowMatchesFilter(
                      row,
                      s.prAnnotations,
                      s.trackFilter,
                      s.needle,
                    )
                  ).length === 0
                ? (
                  <cf-text tone="muted">
                    No pull requests match the current filter.
                  </cf-text>
                )
                : (
                  <cf-vstack gap="2">
                    {s.githubSnapshotPrs
                      .filter((row) =>
                        rowMatchesFilter(
                          row,
                          s.prAnnotations,
                          s.trackFilter,
                          s.needle,
                        )
                      )
                      .map((row) => {
                        const stale = isAstraVerdictStale(
                          row.astraVerdict,
                          row.astraUpdatedAt,
                          row.astraCommitId,
                          row.headSha,
                          row.headCommittedAt,
                        );
                        const bucket = classifyPrBucketFromScalars(
                          row.state,
                          row.isDraft,
                          row.checkRollup,
                          row.astraVerdict,
                          stale,
                          row.cubicThreadsUnknown,
                          row.cubicUnresolvedThreads,
                          row.mergeable,
                        );
                        const bucketTone: SemanticTone = bucket === "ready"
                          ? "green"
                          : bucket === "in-review"
                          ? "orange"
                          : "neutral";
                        const cubicText = row.cubicThreadsUnknown
                          ? "Cubic: unknown"
                          : `Cubic: ${row.cubicUnresolvedThreads} unresolved${
                            row.cubicSignedOff ? " · signed off" : ""
                          }`;
                        const ann = findAnnotation(s.prAnnotations, row.key);
                        const isEditing = s.editingPrKey === row.key;
                        return (
                          <div style="padding:10px 12px;border:1px solid var(--cf-theme-color-border);border-radius:6px;">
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
                                  style="flex-wrap:wrap;min-width:0;flex:1;"
                                >
                                  <span style={semanticPillStyle(bucketTone)}>
                                    {bucket}
                                  </span>
                                  {row.mergeable === "CONFLICTING" && (
                                    <span style={semanticPillStyle("red")}>
                                      Conflict
                                    </span>
                                  )}
                                  <cf-badge
                                    size="sm"
                                    color="neutral"
                                    variant="outline"
                                  >
                                    {trackShortLabel(row.track)}
                                  </cf-badge>
                                  {ann.priority === "high" && (
                                    <span style={semanticPillStyle("red")}>
                                      High
                                    </span>
                                  )}
                                  {isSafeHttpUrl(row.url)
                                    ? (
                                      <a
                                        href={row.url}
                                        style="font-weight:700;color:inherit;"
                                      >
                                        {row.key}
                                      </a>
                                    )
                                    : (
                                      <cf-text style="font-weight:700;">
                                        {row.key}
                                      </cf-text>
                                    )}
                                  <cf-text
                                    variant="body-large"
                                    style="font-weight:500;"
                                  >
                                    {row.title}
                                  </cf-text>
                                </cf-hstack>
                                <cf-hstack gap="2" align="center">
                                  <cf-text variant="caption" tone="muted">
                                    {row.author} ·{" "}
                                    {formatIsoDay(row.updatedAt, utcDay)}
                                  </cf-text>
                                  {s.canEdit && (
                                    <cf-button
                                      size="sm"
                                      variant="ghost"
                                      aria-label={`Annotate ${row.key}`}
                                      onClick={() =>
                                        openAnnotator({
                                          key: row.key,
                                          priority: ann.priority,
                                          note: ann.note,
                                        })}
                                    >
                                      {isEditing ? "Close" : "Note"}
                                    </cf-button>
                                  )}
                                </cf-hstack>
                              </cf-hstack>
                              <cf-hstack
                                gap="2"
                                align="center"
                                style="flex-wrap:wrap;"
                              >
                                <span
                                  style={checkRollupPillStyle(row.checkRollup)}
                                >
                                  CI: {row.checkRollup}
                                </span>
                                <span style={semanticPillStyle("neutral")}>
                                  {astraVerdictLabel(row.astraVerdict, stale)}
                                </span>
                                <span style={semanticPillStyle("neutral")}>
                                  {cubicText}
                                </span>
                                <cf-text variant="caption" tone="muted">
                                  {row.headRefName}
                                </cf-text>
                              </cf-hstack>
                              {row.astraSummary !== "" && (
                                <cf-text variant="caption" tone="muted">
                                  Astra: {row.astraSummary}
                                </cf-text>
                              )}
                              {ann.note !== "" && (
                                <cf-text variant="body-compact">
                                  Note: {ann.note}
                                </cf-text>
                              )}
                              {s.canEdit && isEditing && (
                                <cf-hstack
                                  gap="2"
                                  align="center"
                                  style="flex-wrap:wrap;padding-top:8px;border-top:1px dashed var(--cf-theme-color-border);"
                                >
                                  <select
                                    aria-label={`Priority for ${row.key}`}
                                    value={s.draftPrPriority}
                                    onChange={prPriorityChange}
                                    style="padding:6px 10px;border-radius:6px;border:1px solid var(--cf-theme-color-border);"
                                  >
                                    <option value="high">High priority</option>
                                    <option value="normal">Normal</option>
                                    <option value="low">Low</option>
                                  </select>
                                  <cf-input
                                    aria-label={`Note for ${row.key}`}
                                    placeholder="Persistent PR note..."
                                    value={s.draftPrNote}
                                    oncf-input={prNoteInput}
                                    style="flex:1;min-width:180px;"
                                  />
                                  <cf-button
                                    size="sm"
                                    variant="solid"
                                    color="primary"
                                    aria-label={`Save note for ${row.key}`}
                                    onClick={() =>
                                      s.annotatePr({
                                        key: row.key,
                                        priority: s.draftPrPriority,
                                        note: s.draftPrNote,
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

          <cf-card>
            <cf-vstack gap="3" style="padding:14px;">
              <cf-heading level={3} noMargin>
                Watched Cross-Author / Overlapping PRs ({watchedPrs.length})
              </cf-heading>
              {watchedPrs.map((w) => (
                <cf-hstack
                  justify="between"
                  align="center"
                  gap="2"
                  style="padding:8px 10px;border:1px solid var(--cf-theme-color-border);border-radius:6px;flex-wrap:wrap;"
                >
                  <cf-hstack gap="2" align="center" style="flex-wrap:wrap;">
                    <cf-badge size="sm" color="neutral" variant="outline">
                      {trackShortLabel(w.track)}
                    </cf-badge>
                    <cf-text style="font-weight:600;">{w.key}</cf-text>
                    {w.reason !== "" && (
                      <cf-text variant="caption" tone="muted">
                        {w.reason}
                      </cf-text>
                    )}
                  </cf-hstack>
                  {s.canEdit && (
                    <cf-button
                      size="sm"
                      variant="ghost"
                      aria-label={`Remove watched PR ${w.key}`}
                      onClick={() => s.removeWatchedPr({ key: w.key })}
                    >
                      Remove
                    </cf-button>
                  )}
                </cf-hstack>
              ))}
              {s.canEdit && (
                <cf-hstack gap="2" align="center" style="flex-wrap:wrap;">
                  <cf-input
                    aria-label="Watch PR shorthand or URL"
                    placeholder="cfs#12852 or GitHub PR URL"
                    value={s.watchPrDraft}
                    oncf-input={watchPrInput}
                    style="min-width:200px;"
                  />
                  <select
                    aria-label="Watched PR track"
                    value={s.watchTrackDraft}
                    onChange={watchTrackChange}
                    style="padding:6px 10px;border-radius:6px;border:1px solid var(--cf-theme-color-border);"
                  >
                    <option value="overlap">Overlap</option>
                    <option value="s1">Story 1</option>
                    <option value="s2">Story 2</option>
                    <option value="s3">Story 3</option>
                    <option value="m0">M0</option>
                  </select>
                  <cf-input
                    aria-label="Watch PR reason"
                    placeholder="Why watch this PR?"
                    value={s.watchReasonDraft}
                    oncf-input={watchReasonInput}
                    style="flex:1;min-width:180px;"
                  />
                  <cf-button
                    size="sm"
                    variant="solid"
                    color="primary"
                    aria-label="Add watched PR"
                    onClick={() =>
                      s.addWatchedPr({
                        pr: s.watchPrDraft,
                        track: s.watchTrackDraft,
                        reason: s.watchReasonDraft,
                      })}
                  >
                    Watch PR
                  </cf-button>
                </cf-hstack>
              )}
            </cf-vstack>
          </cf-card>
        </cf-vstack>
      ),
    };
  },
);
