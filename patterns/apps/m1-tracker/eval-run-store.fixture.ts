/** Test fixture mirroring `patterns/apps/eval-run-store/main.tsx` for M1Tracker tests. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
} from "@commonfabric/pattern-language";

interface FixtureRow {
  key: string;
  suite: string;
  runId: string;
  runLabel: string;
  date: string;
  commit: string;
  passed: number;
  failed: number;
  summary: string;
  updatedAt: number;
}

interface FixtureState {
  runs: PerSpace<Default<FixtureRow[], []>>;
}

const recordRun = handler<
  {
    suite: string;
    runId: string;
    runLabel: string;
    date: string;
    commit: string;
    passed: number;
    failed: number;
    summary: string;
  },
  FixtureState
>((ev, s, { time }) => {
  const key = `${ev.suite.trim().toLowerCase()}:${ev.runId.trim()}`;
  const existing = s.runs.find((r) => r.key === key);
  if (existing !== undefined) {
    existing.runLabel = ev.runLabel;
    existing.passed = ev.passed;
    existing.failed = ev.failed;
    existing.summary = ev.summary;
    existing.updatedAt = time;
  } else {
    s.runs.push({
      key,
      suite: ev.suite.trim().toLowerCase(),
      runId: ev.runId.trim(),
      runLabel: ev.runLabel,
      date: ev.date,
      commit: ev.commit,
      passed: ev.passed,
      failed: ev.failed,
      summary: ev.summary,
      updatedAt: time,
    });
  }
});

export const EvalRunStoreFixture = pattern(
  (s: PatternState<FixtureState>) => {
    return {
      runCount: s.runs.length,
      latestSummaryMarkdown: s.runs
        .map((r) => `- **${r.suite.toUpperCase()}** · ${r.runLabel}`)
        .join("\n"),
      recordRun: recordRun(s),
    };
  },
);
