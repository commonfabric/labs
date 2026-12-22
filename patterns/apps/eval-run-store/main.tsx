// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/**
 * EvalRunStore — Generic Compiled Row Runtime v2 store for automated eval &
 * story-run scorecards.
 *
 * Designed as a reusable reactive data source: test runners publish outcomes
 * via `recordRun` (idempotent upsert keyed by `suite:runId`), and downstream
 * trackers or Weaver artifacts compose `runItems` reactively via `InstanceRef`.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  type Principal,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

export interface EvalRunRow {
  key: string;
  suite: string;
  runId: string;
  runLabel: string;
  date: string;
  commit: string;
  passed: number;
  failed: number;
  notReached: number;
  notJudged: number;
  durationMin: number;
  costUsd: number;
  summary: string;
  updatedAt: number;
}

export type EvalRunItem = {
  key: string;
  suite: string;
  runId: string;
  runLabel: string;
  date: string;
  commit: string;
  passed: number;
  failed: number;
  notReached: number;
  notJudged: number;
  durationMin: number;
  costUsd: number;
  summary: string;
  updatedAt: number;
};

export interface ActivityRow {
  body: string;
  actor: Principal;
  at: number;
}

export interface EvalRunStoreState {
  title: PerSpace<Default<string, "Eval Run Store">>;
  runs: PerSpace<Default<EvalRunRow[], []>>;
  activity: PerSpace<Default<ActivityRow[], []>>;
}

export type RecordRunEvent = {
  suite: string;
  runId: string;
  runLabel: string;
  date: string;
  commit: string;
  passed: number;
  failed: number;
  notReached?: number;
  notJudged?: number;
  durationMin?: number;
  costUsd?: number;
  summary: string;
};

export type RemoveRunEvent = {
  key: string;
};

function normalizeKey(suite: string, runId: string): string {
  return `${suite.trim().toLowerCase()}:${runId.trim()}`;
}

function pillStyle(passed: number, failed: number): string {
  const base =
    "display:inline-flex;align-items:center;padding:3px 10px;border-radius:9999px;font-size:0.85rem;font-weight:600;white-space:nowrap;";
  if (failed === 0 && passed > 0) {
    return base +
      "background-color:rgba(33,193,123,0.16);color:#166534;border:1px solid #21c17b;";
  }
  return base +
    "background-color:rgba(250,204,21,0.22);color:#854d0e;border:1px solid #eab308;";
}

const recordRunHandler = handler<RecordRunEvent, EvalRunStoreState>(
  (
    {
      suite: rawSuite,
      runId: rawRunId,
      runLabel: rawLabel,
      date: rawDate,
      commit: rawCommit,
      passed,
      failed,
      notReached,
      notJudged,
      durationMin,
      costUsd,
      summary: rawSummary,
    },
    state,
    { issuer, time },
  ) => {
    const suite = rawSuite.trim().toLowerCase();
    const runId = rawRunId.trim();
    const runLabel = rawLabel.trim();
    if (suite === "" || runId === "") {
      throw new Error("suite and runId are required.");
    }
    const key = normalizeKey(suite, runId);
    const date = rawDate.trim() || new Date(time).toISOString().slice(0, 10);
    const commit = rawCommit.trim() || "unknown";
    const summary = rawSummary.trim();
    const label = runLabel || runId;
    const existing = state.runs.find((r) => r.key === key);
    if (existing !== undefined) {
      existing.suite = suite;
      existing.runId = runId;
      existing.runLabel = label;
      existing.date = date;
      existing.commit = commit;
      existing.passed = passed;
      existing.failed = failed;
      existing.notReached = notReached ?? 0;
      existing.notJudged = notJudged ?? 0;
      existing.durationMin = durationMin ?? 0;
      existing.costUsd = costUsd ?? 0;
      existing.summary = summary;
      existing.updatedAt = time;
    } else {
      state.runs.push({
        key,
        suite,
        runId,
        runLabel: label,
        date,
        commit,
        passed,
        failed,
        notReached: notReached ?? 0,
        notJudged: notJudged ?? 0,
        durationMin: durationMin ?? 0,
        costUsd: costUsd ?? 0,
        summary,
        updatedAt: time,
      });
    }
    state.activity.push({
      body: `Recorded ${suite} ${label} (${passed} pass / ${failed} fail)`,
      actor: issuer,
      at: time,
    });
  },
);

const removeRunHandler = handler<RemoveRunEvent, EvalRunStoreState>(
  ({ key: rawKey }, state, { issuer, time }) => {
    const key = rawKey.trim();
    if (key === "") return;
    const existing = state.runs.find((r) => r.key === key);
    if (existing !== undefined) {
      state.runs.remove(existing);
      state.activity.push({
        body: `Removed run ${key}`,
        actor: issuer,
        at: time,
      });
    }
  },
);

function compareRunsNewestFirst(a: EvalRunRow, b: EvalRunRow): number {
  if (a.date !== b.date) return a.date > b.date ? -1 : 1;
  if (a.updatedAt !== b.updatedAt) return b.updatedAt - a.updatedAt;
  return a.key < b.key ? 1 : a.key > b.key ? -1 : 0;
}

function projectRun(row: EvalRunRow): EvalRunItem {
  return {
    key: row.key,
    suite: row.suite,
    runId: row.runId,
    runLabel: row.runLabel,
    date: row.date,
    commit: row.commit,
    passed: row.passed,
    failed: row.failed,
    notReached: row.notReached,
    notJudged: row.notJudged,
    durationMin: row.durationMin,
    costUsd: row.costUsd,
    summary: row.summary,
    updatedAt: row.updatedAt,
  };
}

function formatLatestSummaryMarkdown(rows: readonly EvalRunItem[]): string {
  if (rows.length === 0) return "No eval runs recorded yet.";
  const latestOnly = rows.filter(
    (row, idx) => rows.findIndex((other) => other.suite === row.suite) === idx,
  );
  return latestOnly
    .map((r) => {
      const earlier = rows.filter((x) => x.suite === r.suite).length - 1;
      const hist = earlier > 0 ? ` (+${earlier} earlier)` : "";
      const safeLabel = r.runLabel.replace(/[\\`*_\[\]\(\)\r\n]/g, " ");
      const safeSummary = r.summary.replace(/[\\`*_\[\]\(\)\r\n]/g, " ");
      return `- **${r.suite.toUpperCase()}** · ${safeLabel} (${r.date}) — **${r.passed} pass / ${r.failed} fail**${hist} · \`${r.commit}\` — ${safeSummary}`;
    })
    .join("\n");
}

export const EvalRunStore = pattern(
  (state: PatternState<EvalRunStoreState>) => {
    const runItems = state.runs
      .toSorted(compareRunsNewestFirst)
      .map(projectRun);
    const recordRun = recordRunHandler(state);
    const removeRun = removeRunHandler(state);

    return {
      [TITLE]: state.title,
      name: state.title,
      runCount: state.runs.length,
      latestSummaryMarkdown: formatLatestSummaryMarkdown(runItems),
      runItems,
      bySuite: (q: { suite: string }) =>
        state.runs
          .filter((r) => r.suite === q.suite)
          .toSorted(compareRunsNewestFirst)
          .map(projectRun),
      activity: state.activity,
      recordRun,
      removeRun,
      [UI]: (
        <cf-vstack
          gap="4"
          style="padding:18px;max-width:960px;margin:0 auto;font-family:system-ui,-apple-system,sans-serif;"
        >
          <cf-card>
            <cf-hstack
              justify="between"
              align="center"
              gap="3"
              style="padding:14px 16px;flex-wrap:wrap;"
            >
              <cf-heading level={1} noMargin>
                {state.title}
              </cf-heading>
              <cf-text variant="body-compact" tone="muted">
                {state.runs.length} recorded runs
              </cf-text>
            </cf-hstack>
          </cf-card>
          <cf-vstack gap="2">
            {state.runs.map((run) => (
              <cf-card>
                <cf-vstack gap="1" style="padding:12px 14px;">
                  <cf-hstack
                    justify="between"
                    align="center"
                    gap="2"
                    style="flex-wrap:wrap;"
                  >
                    <cf-text variant="body-large" style="font-weight:600;">
                      [{run.suite.toUpperCase()}] {run.runLabel} ({run.date})
                    </cf-text>
                    <span style={pillStyle(run.passed, run.failed)}>
                      {run.passed} pass / {run.failed} fail
                    </span>
                  </cf-hstack>
                  <cf-text variant="caption" tone="muted">
                    id: {run.key} · commit: {run.commit} ·{" "}
                    {run.durationMin}m · ${run.costUsd}
                  </cf-text>
                  <cf-text variant="body-compact">{run.summary}</cf-text>
                </cf-vstack>
              </cf-card>
            ))}
          </cf-vstack>
        </cf-vstack>
      ),
    };
  },
);

export default EvalRunStore;
