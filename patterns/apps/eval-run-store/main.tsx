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

function normalizeSuite(raw: string): string {
  return raw.trim().toLowerCase();
}

function normalizeKey(suite: string, runId: string): string {
  return `${normalizeSuite(suite)}:${runId.trim()}`;
}

function assertNonNegativeInt(value: number): void {
  if (!Number.isFinite(value) || !Number.isInteger(value) || value < 0) {
    throw new Error("Score count must be a non-negative integer.");
  }
}

function assertNonNegativeFinite(value: number): void {
  if (!Number.isFinite(value) || value < 0) {
    throw new Error("Duration and cost must be non-negative finite numbers.");
  }
}

function isDigits(s: string): boolean {
  return /^\d+$/.test(s);
}

function daysInMonth(year: number, month: number): number {
  if (month === 2) {
    const leap = (year % 4 === 0 && year % 100 !== 0) || year % 400 === 0;
    return leap ? 29 : 28;
  }
  if (month === 4 || month === 6 || month === 9 || month === 11) return 30;
  return 31;
}

function isValidIsoTimeSuffix(timePart: string): boolean {
  if (
    !/^\d{2}:\d{2}(:\d{2}(\.\d{1,9})?)?(Z|[+-]\d{2}:\d{2})$/.test(timePart)
  ) {
    return false;
  }
  const hour = Number(timePart.slice(0, 2));
  const minute = Number(timePart.slice(3, 5));
  if (hour > 23 || minute > 59) return false;
  if (timePart.slice(5, 6) === ":") {
    const second = Number(timePart.slice(6, 8));
    if (second > 59) return false;
  }
  if (!timePart.endsWith("Z")) {
    const offset = timePart.slice(timePart.length - 5);
    const tzHour = Number(offset.slice(0, 2));
    const tzMinute = Number(offset.slice(3, 5));
    if (tzHour > 23 || tzMinute > 59) return false;
  }
  return true;
}

function parseIsoDateKey(raw: string): string {
  const trimmed = raw.trim();
  if (trimmed === "") return "";
  const tIdx = trimmed.indexOf("T");
  if (tIdx >= 0 && !isValidIsoTimeSuffix(trimmed.slice(tIdx + 1))) {
    return "";
  }
  const datePart = tIdx >= 0 ? trimmed.slice(0, tIdx) : trimmed;
  const parts = datePart.split("-");
  if (parts.length !== 3) return "";
  const yStr = parts.at(0) ?? "";
  const mStr = parts.at(1) ?? "";
  const dStr = parts.at(2) ?? "";
  if (
    yStr.length !== 4 ||
    mStr.length < 1 || mStr.length > 2 ||
    dStr.length < 1 || dStr.length > 2 ||
    !isDigits(yStr) || !isDigits(mStr) || !isDigits(dStr)
  ) {
    return "";
  }
  const year = Number(yStr);
  const month = Number(mStr);
  const day = Number(dStr);
  if (month < 1 || month > 12 || day < 1 || day > daysInMonth(year, month)) {
    return "";
  }
  const mm = month < 10 ? `0${month}` : `${month}`;
  const dd = day < 10 ? `0${day}` : `${day}`;
  return `${yStr}-${mm}-${dd}`;
}

function normalizeIsoDate(raw: string, fallbackTime: number): string {
  const trimmed = raw.trim();
  if (trimmed === "") {
    return new Date(fallbackTime).toISOString().slice(0, 10);
  }
  const parsed = parseIsoDateKey(trimmed);
  if (parsed === "") {
    throw new Error(
      "date must be a valid YYYY-MM-DD calendar date or ISO-8601 timestamp.",
    );
  }
  return parsed;
}

function escapeMarkdownText(raw: string): string {
  return raw.replace(/[\\`*_\[\]\(\)<>\r\n|]/g, " ");
}

function pillStyle(passed: number, failed: number): string {
  const base =
    "display:inline-flex;align-items:center;padding:3px 10px;border-radius:9999px;font-size:0.85rem;font-weight:600;white-space:nowrap;border-width:1px;border-style:solid;border-color:var(--cf-theme-border);background-color:var(--cf-theme-surface-muted);";
  if (failed === 0 && passed > 0) {
    return base + "color:var(--cf-theme-success);";
  }
  return base + "color:var(--cf-theme-warning);";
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
    const suite = normalizeSuite(rawSuite);
    const runId = rawRunId.trim();
    const runLabel = rawLabel.trim();
    if (suite === "" || runId === "") {
      throw new Error("suite and runId are required.");
    }
    if (suite.includes(":")) {
      throw new Error("suite must not contain ':'.");
    }
    const safeNotReached = notReached ?? 0;
    const safeNotJudged = notJudged ?? 0;
    const safeDurationMin = durationMin ?? 0;
    const safeCostUsd = costUsd ?? 0;
    assertNonNegativeInt(passed);
    assertNonNegativeInt(failed);
    assertNonNegativeInt(safeNotReached);
    assertNonNegativeInt(safeNotJudged);
    assertNonNegativeFinite(safeDurationMin);
    assertNonNegativeFinite(safeCostUsd);
    const key = normalizeKey(suite, runId);
    const date = normalizeIsoDate(rawDate, time);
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
      existing.notReached = safeNotReached;
      existing.notJudged = safeNotJudged;
      existing.durationMin = safeDurationMin;
      existing.costUsd = safeCostUsd;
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
        notReached: safeNotReached,
        notJudged: safeNotJudged,
        durationMin: safeDurationMin,
        costUsd: safeCostUsd,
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
  const aDate = parseIsoDateKey(a.date);
  const bDate = parseIsoDateKey(b.date);
  if (aDate !== bDate) return aDate > bDate ? -1 : 1;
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
    (row, idx) =>
      rows.findIndex(
        (other) => normalizeSuite(other.suite) === normalizeSuite(row.suite),
      ) === idx,
  );
  return latestOnly
    .map((r) => {
      const suiteKey = normalizeSuite(r.suite);
      const earlier = rows.filter((x) => normalizeSuite(x.suite) === suiteKey)
        .length - 1;
      const hist = earlier > 0 ? ` (+${earlier} earlier)` : "";
      const safeSuite = escapeMarkdownText(suiteKey.toUpperCase());
      const safeLabel = escapeMarkdownText(r.runLabel);
      const safeDate = escapeMarkdownText(r.date);
      const safeCommit = escapeMarkdownText(r.commit);
      const safeSummary = escapeMarkdownText(r.summary);
      return `- **${safeSuite}** · ${safeLabel} (${safeDate}) — **${r.passed} pass / ${r.failed} fail**${hist} · \`${safeCommit}\` — ${safeSummary}`;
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
          .filter((r) => normalizeSuite(r.suite) === normalizeSuite(q.suite))
          .toSorted(compareRunsNewestFirst)
          .map(projectRun),
      activity: state.activity,
      recordRun,
      removeRun,
      [UI]: (
        <cf-vstack
          gap="4"
          style="padding:18px;max-width:960px;margin:0 auto;"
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
