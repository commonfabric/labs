/** Compiled Row Runtime v2 tests for dynamic EvalRunStore cross-space linking. */

import { control, test } from "@commonfabric/pattern-language/test";
import { EvalRunStoreFixture } from "./eval-run-store.fixture.ts";
import { M1Tracker } from "./main.tsx";

export const dynamicLiveEvalRunStoreLinking = test(
  "links EvalRunStore dynamically via linkSources, renders live summary banner through M1Tracker, reacts to updates and date corrections, and hides when cleared",
  (t) => {
    const owner = t.owner("Gideon");
    const reader = t.reader("Teammate");
    const evalStore = EvalRunStoreFixture({});
    const app = M1Tracker({});
    return [
      owner.sees(app.evalRunStoreLive, false),
      owner.sees(app.evalRunCount, 0),
      owner.sees(
        control("region", "Live EvalRunStore banner", app).style.display,
        "none",
      ),
      owner.sees(control("cf-markdown", "", app).content, ""),
      // Reader cannot relink sources.
      reader.sends(app.linkSources, { evalRunStore: evalStore }).refused(
        "policy",
      ),
      // Owner links EvalRunStore dynamically after instantiation.
      owner.sends(app.linkSources, { evalRunStore: evalStore }),
      owner.sees(app.evalRunStoreLive, true),
      owner.sees(
        control("region", "Live EvalRunStore banner", app).style.display,
        "block",
      ),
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
      // Assert rendered banner content directly through M1Tracker (fails if banner markdown is blank).
      owner.sees(
        control("cf-markdown", "", app).content,
        "- **S1** · Story 1 Run 6 (2026-12-22) — **15 pass / 0 fail** · `b388c2e0ad` — All 15 steps passing on row runtime.",
      ),
      // Same-key upsert updates rendered banner content reactively.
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
        control("cf-markdown", "", app).content,
        "- **S1** · Story 1 Run 6 (verified) (2026-12-23) — **15 pass / 0 fail** · `c499d3f1be` — Verified clean on Watershed.",
      ),
      reader.sees(app.evalRunStoreLive, true),
      reader.sees(app.evalRunCount, 2),
      reader.sees(
        control("cf-markdown", "", app).content,
        "- **S1** · Story 1 Run 6 (verified) (2026-12-23) — **15 pass / 0 fail** · `c499d3f1be` — Verified clean on Watershed.",
      ),
      // Correcting run-6's date backwards (Dec 23 -> Dec 19) promotes run-5 (Dec 21) to latest.
      owner.sends(evalStore.recordRun, {
        suite: "s1",
        runId: "run-6",
        runLabel: "Story 1 Run 6 (backdated)",
        date: "2026-12-19",
        commit: "c499d3f1be",
        passed: 15,
        failed: 0,
        summary: "Corrected date to Dec 19.",
      }),
      owner.sees(
        control("cf-markdown", "", app).content,
        "- **S1** · Story 1 Run 5 (2026-12-21) — **10 pass / 4 fail** · `a277f1d9bc` — Earlier row-runtime run.",
      ),
      // Unlinking hides the banner and clears its rendered content.
      owner.sends(app.linkSources, { clearEvalRunStore: true }),
      owner.sees(app.evalRunStoreLive, false),
      owner.sees(app.evalRunCount, 0),
      owner.sees(
        control("region", "Live EvalRunStore banner", app).style.display,
        "none",
      ),
      owner.sees(control("cf-markdown", "", app).content, ""),
    ];
  },
);
