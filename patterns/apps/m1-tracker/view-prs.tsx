// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Stateless Actionable PR Pipeline sub-pattern for M1Tracker. */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  astraVerdictLabel,
  checkRollupPillStyle,
  isSafeHttpUrl,
  semanticPillStyle,
  type SemanticTone,
  trackShortLabel,
} from "./helpers.ts";
import type { RemoveWatchedPrEvent } from "./mutations.ts";
import {
  classifyPrBucketFromScalars,
  isAstraVerdictStale,
} from "./pr-readiness.ts";
import type {
  PrAnnotationRow,
  PriorityLevel,
  SnapshotPrRow,
  WatchedPrRow,
} from "./types.ts";
import { ciBadgeText, findAnnotation, prMetaText } from "./view-helpers.ts";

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
  editingPrKey: string;
  removeWatchedPr: Verb<RemoveWatchedPrEvent>;
  onToggleAnnotator: Verb<{ id: string; status: string; note: string }>;
}

function rowMatchesFilter(
  row: SnapshotPrRow,
  trackFilter: string,
  needle: string,
): boolean {
  if (trackFilter !== "all" && row.track !== trackFilter) return false;
  if (needle === "") return true;
  return `${row.key} ${row.title} ${row.author} ${row.headRefName} ${row.astraSummary}`
    .toLowerCase()
    .includes(needle);
}

function bucketBadgeLabel(
  bucket: string,
  mergeable: string,
  priority: PriorityLevel,
): string {
  const c = mergeable === "CONFLICTING" ? `${bucket} · conflict` : bucket;
  return priority === "high" ? `${c} · high` : c;
}

export const PrPipelineView = pattern(
  (s: PatternState<PrPipelineViewInput>) => {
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
                    {s.githubGeneratedAt.slice(0, 10)}
                  </cf-text>
                )}
              </cf-hstack>
              <cf-text variant="body-compact" tone="muted">
                {s.githubSnapshotPrs.length} synced · {s.watchedPrs.length}{" "}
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
                Actionable PR Pipeline ({s.githubSnapshotPrs.length})
              </cf-heading>
              {s.githubSnapshotPrs.length === 0
                ? (
                  <cf-text tone="muted">
                    No synced pull requests loaded yet.
                  </cf-text>
                )
                : (
                  <cf-vstack gap="2">
                    {s.githubSnapshotPrs
                      .filter((row) =>
                        rowMatchesFilter(row, s.trackFilter, s.needle)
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
                        const bucketTone: SemanticTone =
                          row.mergeable === "CONFLICTING"
                            ? "red"
                            : bucket === "ready"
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
                                  style="flex-wrap:wrap;min-width:0;flex:1;"
                                >
                                  <span style={semanticPillStyle(bucketTone)}>
                                    {bucketBadgeLabel(
                                      bucket,
                                      row.mergeable,
                                      ann.priority,
                                    )}
                                  </span>
                                  <cf-badge
                                    size="sm"
                                    color="neutral"
                                    variant="outline"
                                  >
                                    {trackShortLabel(row.track)}
                                  </cf-badge>
                                  <a
                                    href={isSafeHttpUrl(row.url)
                                      ? row.url
                                      : "#"}
                                    style="font-weight:700;color:inherit;"
                                  >
                                    {row.key}
                                  </a>
                                  <cf-text
                                    variant="body-large"
                                    style="font-weight:500;"
                                  >
                                    {row.title}
                                  </cf-text>
                                </cf-hstack>
                                <cf-hstack gap="2" align="center">
                                  <cf-text variant="caption" tone="muted">
                                    {row.author} · {row.updatedAt.slice(0, 10)}
                                  </cf-text>
                                  <cf-button
                                    size="sm"
                                    variant="ghost"
                                    disabled={!s.canEdit}
                                    aria-label={`Annotate ${row.key}`}
                                    onClick={() =>
                                      s.onToggleAnnotator({
                                        id: s.editingPrKey === row.key
                                          ? ""
                                          : row.key,
                                        status: `${ann.priority}`,
                                        note: ann.note,
                                      })}
                                  >
                                    {s.editingPrKey === row.key
                                      ? "Close"
                                      : "Note"}
                                  </cf-button>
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
                                  {ciBadgeText(
                                    row.checkRollup,
                                    row.failedChecks.length,
                                  )}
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
                              <cf-text variant="caption" tone="muted">
                                {prMetaText(
                                  row.failedChecks,
                                  row.astraSummary,
                                  ann.note,
                                )}
                              </cf-text>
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
                Watched Cross-Author / Overlapping PRs ({s.watchedPrs.length})
              </cf-heading>
              {s.watchedPrs.map((w) => (
                <cf-hstack
                  justify="between"
                  align="center"
                  gap="2"
                  style="padding:8px 10px;border:1px solid #e5e7eb;border-radius:6px;flex-wrap:wrap;"
                >
                  <cf-hstack gap="2" align="center" style="flex-wrap:wrap;">
                    <cf-badge size="sm" color="neutral" variant="outline">
                      {trackShortLabel(w.track)}
                    </cf-badge>
                    <cf-text style="font-weight:600;">{w.key}</cf-text>
                    <cf-text variant="caption" tone="muted">
                      {w.reason}
                    </cf-text>
                  </cf-hstack>
                  <cf-button
                    size="sm"
                    variant="ghost"
                    disabled={!s.canEdit}
                    aria-label={`Remove watched PR ${w.key}`}
                    onClick={() => s.removeWatchedPr({ key: w.key })}
                  >
                    Remove
                  </cf-button>
                </cf-hstack>
              ))}
            </cf-vstack>
          </cf-card>
        </cf-vstack>
      ),
    };
  },
);
