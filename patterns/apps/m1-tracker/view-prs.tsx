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
  isSafeHttpUrl,
  PILL_NEUTRAL,
  semanticPillStyle,
  trackShortLabel,
} from "./helpers.ts";
import type { RemoveWatchedPrEvent } from "./mutations.ts";
import {
  classifyPrBucketFromScalars,
  isAstraVerdictStale,
} from "./pr-readiness.ts";
import type { PrAnnotationRow, SnapshotPrRow, WatchedPrRow } from "./types.ts";
import {
  ciBadgeText,
  editorWrapStyle,
  filteredSectionHeading,
  findAnnotation,
  prMetaText,
} from "./view-helpers.ts";

export interface PrPipelineViewInput {
  githubStoreLive: boolean;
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

function snapshotStatusLine(
  row: SnapshotPrRow,
  liveOverridden: boolean,
  annotations: readonly PrAnnotationRow[],
): string {
  const stale = isAstraVerdictStale(
    row.astraVerdict,
    row.astraUpdatedAt,
    row.astraCommitId,
    row.headSha,
    row.headCommittedAt,
  );
  const bucket = liveOverridden
    ? "live (see above)"
    : classifyPrBucketFromScalars(
      row.state,
      row.isDraft,
      row.checkRollup,
      row.astraVerdict,
      stale,
      row.cubicThreadsUnknown,
      row.cubicUnresolvedThreads,
      row.mergeable,
    );
  const ann = findAnnotation(annotations, row.key);
  const conflict = row.mergeable === "CONFLICTING" ? " · conflict" : "";
  const pri = ann.priority === "high" ? " · high" : "";
  const noteStr = ann.note !== "" ? ` · Note: ${ann.note}` : "";
  const ci = ciBadgeText(row.checkRollup, row.failedChecks.length);
  const astra = astraVerdictLabel(row.astraVerdict, stale);
  const cubic = row.cubicThreadsUnknown
    ? "Cubic: unknown"
    : `Cubic: ${row.cubicUnresolvedThreads} unresolved${
      row.cubicSignedOff ? " · signed off" : ""
    }`;
  return `${bucket}${conflict}${pri} · ${ci} · ${astra} · ${cubic}${noteStr}`;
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
              <span
                style={semanticPillStyle(
                  s.githubStoreLive ? "green" : "neutral",
                )}
              >
                {s.githubStoreLive
                  ? "Live cf-github-store bound"
                  : "No live cf-github-store bound"}
              </span>
              <cf-text variant="body-compact" tone="muted">
                {s.githubSnapshotPrs.length} synced · {s.watchedPrs.length}{" "}
                watched
                {s.githubGeneratedAt !== ""
                  ? ` · ${s.githubSource || "sync-m1"} ${
                    s.githubGeneratedAt.slice(0, 10)
                  }`
                  : ""}
              </cf-text>
            </cf-hstack>
          </cf-card>

          <div style={editorWrapStyle(s.githubStoreLive)}>
            <cf-card>
              <cf-vstack gap="2" style="padding:14px;">
                <cf-heading level={2} noMargin>
                  Live cf-github-store PRs
                </cf-heading>
                <cf-markdown content={s.liveStoreMarkdown} />
              </cf-vstack>
            </cf-card>
          </div>

          <cf-card>
            <cf-vstack gap="2" style="padding:14px;">
              <cf-heading level={2} noMargin>
                {filteredSectionHeading(
                  "Actionable PR Pipeline",
                  s.githubSnapshotPrs.filter((row) =>
                    rowMatchesFilter(row, s.trackFilter, s.needle)
                  ).length,
                  s.githubSnapshotPrs.length,
                  "No synced pull requests loaded yet.",
                  "No pull requests match the current filter.",
                )}
              </cf-heading>
              {s.githubSnapshotPrs
                .filter((row) => rowMatchesFilter(row, s.trackFilter, s.needle))
                .map((row) => (
                  <div style="padding:10px 12px;border:1px solid #e5e7eb;border-radius:6px;">
                    <cf-hstack
                      justify="between"
                      align="center"
                      gap="2"
                      style="flex-wrap:wrap;"
                    >
                      <cf-markdown
                        content={isSafeHttpUrl(row.url)
                          ? `[**${row.key}**](${row.url})`
                          : `**${row.key}**`}
                      />
                      <cf-text
                        variant="body-large"
                        style="font-weight:500;flex:1;"
                      >
                        [{trackShortLabel(row.track)}] {row.title}
                      </cf-text>
                      <cf-button
                        size="sm"
                        variant="ghost"
                        disabled={!s.canEdit}
                        aria-label={`Annotate ${row.key}`}
                        onClick={() =>
                          s.onToggleAnnotator({
                            id: s.editingPrKey === row.key ? "" : row.key,
                            status: `${
                              findAnnotation(s.prAnnotations, row.key).priority
                            }`,
                            note: findAnnotation(s.prAnnotations, row.key).note,
                          })}
                      >
                        {s.editingPrKey === row.key ? "Close" : "Note"}
                      </cf-button>
                    </cf-hstack>
                    <cf-hstack gap="2" align="center" style="flex-wrap:wrap;">
                      <span style={PILL_NEUTRAL}>
                        {snapshotStatusLine(
                          row,
                          s.githubStoreLive && (
                            s.liveStoreMarkdown.includes(`[${row.key}](`) ||
                            s.liveStoreMarkdown.includes(`- ${row.key} `)
                          ),
                          s.prAnnotations,
                        )}
                      </span>
                      <cf-text variant="caption" tone="muted">
                        {row.author} · {row.headRefName}
                      </cf-text>
                    </cf-hstack>
                    <cf-text variant="caption" tone="muted">
                      {prMetaText(row.failedChecks, row.astraSummary, "")}
                    </cf-text>
                  </div>
                ))}
            </cf-vstack>
          </cf-card>

          <cf-card>
            <cf-vstack gap="2" style="padding:14px;">
              <cf-heading level={3} noMargin>
                Watched Cross-Author / Overlapping PRs ({s.watchedPrs.length})
              </cf-heading>
              {s.watchedPrs.map((w) => (
                <cf-hstack
                  justify="between"
                  align="center"
                  gap="2"
                  style="padding:8px 10px;border:1px solid #e5e7eb;border-radius:6px;"
                >
                  <cf-text variant="body-compact" style="flex:1;">
                    [{trackShortLabel(w.track)}] {w.key} — {w.reason}
                  </cf-text>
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
