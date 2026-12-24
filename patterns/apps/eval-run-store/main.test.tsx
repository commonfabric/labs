/** Compiled Row Runtime v2 tests for EvalRunStore. */

import { test } from "@commonfabric/pattern-language/test";
import { EvalRunStore } from "./main.tsx";

export const upsertAndReaderAcl = test(
  "records eval runs idempotently by suite:runId, serves scalar runItems, and blocks readers from mutating",
  (t) => {
    const owner = t.owner("Gideon");
    const writer = t.writer("Runner");
    const reader = t.reader("Viewer");
    const store = EvalRunStore({});
    return [
      owner.sees(store.runCount, 0),
      owner.sees(store.runItems, []),
      writer.sends(store.recordRun, {
        suite: "s1",
        runId: "run-5",
        runLabel: "Story 1 Run 5",
        date: "2026-12-22",
        commit: "a277f1d9bc",
        passed: 3,
        failed: 1,
        notReached: 11,
        notJudged: 0,
        durationMin: 18.4,
        costUsd: 2.15,
        summary: "Initial row-runtime pass.",
      }),
      writer.sends(store.recordRun, {
        suite: "s1",
        runId: "run-6",
        runLabel: "Story 1 Run 6",
        date: "2026-12-22",
        commit: "b388c2e0ad",
        passed: 15,
        failed: 0,
        notReached: 0,
        notJudged: 0,
        durationMin: 22.0,
        costUsd: 3.4,
        summary: "All 15 steps passing on row runtime.",
      }),
      owner.sees(store.runCount, 2),
      // Re-recording the same (suite, runId) updates in place without duplicating.
      owner.sends(store.recordRun, {
        suite: "S1",
        runId: "run-6",
        runLabel: "Story 1 Run 6 (verified)",
        date: "2026-12-22",
        commit: "b388c2e0ad",
        passed: 15,
        failed: 0,
        notReached: 0,
        notJudged: 0,
        durationMin: 22.0,
        costUsd: 3.4,
        summary: "Verified clean on Watershed.",
      }),
      owner.sees(store.runCount, 2),
      reader.sees(store.runCount, 2),
      reader.sees(store.runItems, [
        {
          key: "s1:run-6",
          suite: "s1",
          runId: "run-6",
          runLabel: "Story 1 Run 6 (verified)",
          passed: 15,
          failed: 0,
        },
        {
          key: "s1:run-5",
          suite: "s1",
          runId: "run-5",
          runLabel: "Story 1 Run 5",
          passed: 3,
          failed: 1,
        },
      ]),
      // Readers cannot mutate.
      reader.sends(store.recordRun, {
        suite: "s2",
        runId: "run-1",
        runLabel: "Unauthorized",
        date: "2026-12-22",
        commit: "deadbeef",
        passed: 0,
        failed: 1,
        summary: "Should be refused.",
      }).refused("policy"),
      reader.sends(store.removeRun, { key: "s1:run-5" }).refused("policy"),
      // Owner removes an obsolete run cleanly.
      owner.sends(store.removeRun, { key: "s1:run-5" }),
      owner.sees(store.runCount, 1),
      owner.sees(store.runItems, [{ key: "s1:run-6" }]),
      // bySuite normalizes casing and whitespace like recordRun.
      owner.sees(store.bySuite, [{ key: "s1:run-6" }]).given({ suite: " S1 " }),
      // Reject invalid suite delimiter and negative/non-integer metrics.
      writer.sends(store.recordRun, {
        suite: "a:b",
        runId: "c",
        runLabel: "Colon suite",
        date: "2026-12-22",
        commit: "abc1234",
        passed: 1,
        failed: 0,
        summary: "Should fail.",
      }).refused("handler"),
      writer.sends(store.recordRun, {
        suite: "s2",
        runId: "bad-count",
        runLabel: "Negative",
        date: "2026-12-22",
        commit: "abc1234",
        passed: -1,
        failed: 0,
        summary: "Should fail.",
      }).refused("handler"),
      writer.sends(store.recordRun, {
        suite: "s2",
        runId: "bad-cost",
        runLabel: "Negative cost",
        date: "2026-12-22",
        commit: "abc1234",
        passed: 1,
        failed: 0,
        costUsd: -0.5,
        summary: "Should fail.",
      }).refused("handler"),
      // Unpadded ISO dates normalize to YYYY-MM-DD so February never outranks December.
      writer.sends(store.recordRun, {
        suite: "s2",
        runId: "run-feb",
        runLabel: "Story 2 Feb",
        date: "2026-2-01",
        commit: "1111111",
        passed: 3,
        failed: 1,
        summary: "Older failing run.",
      }),
      writer.sends(store.recordRun, {
        suite: "s2",
        runId: "run-dec",
        runLabel: "Story 2 Dec",
        date: "2026-12-22",
        commit: "2222222",
        passed: 12,
        failed: 0,
        summary: "Latest passing run.",
      }),
      reader.sees(store.bySuite, [
        { key: "s2:run-dec", date: "2026-12-22", passed: 12, failed: 0 },
        { key: "s2:run-feb", date: "2026-02-01", passed: 3, failed: 1 },
      ]).given({ suite: "s2" }),
      reader.sees(
        store.latestSummaryMarkdown,
        "- **S2** · Story 2 Dec (2026-12-22) — **12 pass / 0 fail** (+1 earlier) · `2222222` — Latest passing run.\n- **S1** · Story 1 Run 6  verified  (2026-12-22) — **15 pass / 0 fail** · `b388c2e0ad` — Verified clean on Watershed.",
      ),
      // Reject non-ISO or impossible calendar dates at the write boundary.
      writer.sends(store.recordRun, {
        suite: "s2",
        runId: "bad-date-1",
        runLabel: "Free form",
        date: "Feb 1, 2026",
        commit: "abc1234",
        passed: 1,
        failed: 0,
        summary: "Should fail.",
      }).refused("handler"),
      writer.sends(store.recordRun, {
        suite: "s2",
        runId: "bad-date-2",
        runLabel: "Impossible date",
        date: "2026-02-30",
        commit: "abc1234",
        passed: 1,
        failed: 0,
        summary: "Should fail.",
      }).refused("handler"),
    ];
  },
);
