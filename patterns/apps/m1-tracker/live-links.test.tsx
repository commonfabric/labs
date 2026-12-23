/** Compiled Row Runtime v2 tests for dynamic EvalRunStore cross-space linking. */

import { test } from "@commonfabric/pattern-language/test";
import { EvalRunStoreFixture } from "./eval-run-store.fixture.ts";
import { M1Tracker } from "./main.tsx";

export const dynamicLiveEvalRunStoreLinking = test(
  "links EvalRunStore dynamically via linkSources, reacts to upserts and latest-per-suite updates, and clears cleanly",
  (t) => {
    const owner = t.owner("Gideon");
    const reader = t.reader("Teammate");
    const evalStore = EvalRunStoreFixture({});
    const app = M1Tracker({});
    return [
      owner.sees(app.evalRunStoreLive, false),
      owner.sees(app.evalRunCount, 0),
      // Reader cannot relink sources.
      reader.sends(app.linkSources, { evalRunStore: evalStore }).refused(
        "policy",
      ),
      // Owner links EvalRunStore dynamically after instantiation.
      owner.sends(app.linkSources, { evalRunStore: evalStore }),
      owner.sees(app.evalRunStoreLive, true),
      owner.sends(evalStore.recordRun, {
        suite: "s1",
        runId: "run-5",
        runLabel: "Story 1 Run 5",
        date: "2026-12-21",
        commit: "a277f1d9bc",
        passed: 10,
        failed: 4,
        summary: "Earlier row-runtime run.",
      }),
      owner.sends(evalStore.recordRun, {
        suite: "s1",
        runId: "run-6",
        runLabel: "Story 1 Run 6",
        date: "2026-12-22",
        commit: "b388c2e0ad",
        passed: 15,
        failed: 0,
        summary: "All 15 steps passing on row runtime.",
      }),
      owner.sees(app.evalRunCount, 2),
      owner.sees(
        evalStore.latestSummaryMarkdown,
        "- **S1** · Story 1 Run 6 (2026-12-22) — **15 pass / 0 fail** · `b388c2e0ad` — All 15 steps passing on row runtime.",
      ),
      // Re-recording an existing suite:runId updates date, commit, and summary in place.
      owner.sends(evalStore.recordRun, {
        suite: "s1",
        runId: "run-6",
        runLabel: "Story 1 Run 6 (verified)",
        date: "2026-12-23",
        commit: "c499d3f1be",
        passed: 15,
        failed: 0,
        summary: "Verified clean on Watershed.",
      }),
      owner.sees(app.evalRunCount, 2),
      owner.sees(
        evalStore.latestSummaryMarkdown,
        "- **S1** · Story 1 Run 6 (verified) (2026-12-23) — **15 pass / 0 fail** · `c499d3f1be` — Verified clean on Watershed.",
      ),
      reader.sees(app.evalRunStoreLive, true),
      reader.sees(app.evalRunCount, 2),
      // Unlinking clears evalRunStoreLive cleanly.
      owner.sends(app.linkSources, { clearEvalRunStore: true }),
      owner.sees(app.evalRunStoreLive, false),
      owner.sees(app.evalRunCount, 0),
    ];
  },
);
