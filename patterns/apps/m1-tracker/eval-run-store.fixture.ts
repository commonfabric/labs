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
  runLabel: string;
  date: string;
  commit: string;
  passed: number;
  failed: number;
  summary: string;
  updatedAt: number;
  isLatest: boolean;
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
  const suite = ev.suite.trim().toLowerCase();
  const key = `${suite}:${ev.runId.trim()}`;
  const existing = s.runs.find((r) => r.key === key);
  if (existing !== undefined) {
    existing.runLabel = ev.runLabel;
    existing.date = ev.date;
    existing.commit = ev.commit;
    existing.passed = ev.passed;
    existing.failed = ev.failed;
    existing.summary = ev.summary;
    existing.updatedAt = time;
  } else {
    s.runs.push({
      key,
      suite,
      runLabel: ev.runLabel,
      date: ev.date,
      commit: ev.commit,
      passed: ev.passed,
      failed: ev.failed,
      summary: ev.summary,
      updatedAt: time,
      isLatest: false,
    });
  }
  // Recompute the single newest row for this suite (handles date corrections backwards too).
  for (const r of s.runs) {
    if (r.suite === suite) {
      r.isLatest = !s.runs.some(
        (other) =>
          other.suite === suite &&
          other.key !== r.key &&
          (other.date > r.date ||
            (other.date === r.date && other.updatedAt > r.updatedAt) ||
            (other.date === r.date && other.updatedAt === r.updatedAt &&
              other.key > r.key)),
      );
    }
  }
});

export const EvalRunStoreFixture = pattern(
  (s: PatternState<FixtureState>) => {
    return {
      runCount: s.runs.length,
      latestSummaryMarkdown: s.runs
        .filter((r) => r.isLatest)
        .map((r) =>
          `- **${r.suite.toUpperCase()}** · ${r.runLabel} (${r.date}) — **${r.passed} pass / ${r.failed} fail** · \`${r.commit}\` — ${r.summary}`
        )
        .join("\n"),
      recordRun: recordRun(s),
    };
  },
);
