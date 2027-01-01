/** Compiled Row Runtime v2 tests for latest-per-track scorecard selection & history toggle. */

import { button, control, test } from "@commonfabric/pattern-language/test";
import { MatrixScorecardsHarness } from "./matrix-scorecards.harness.tsx";

export const mixedDateFormatsSelectExactlyOneLatestCard = test(
  "selects exactly one latest scorecard and keeps history toggle accessible when ISO and free-form dates mix",
  (t) => {
    const owner = t.owner("Gideon");
    const reader = t.reader("Alex");
    const view = MatrixScorecardsHarness({});
    return [
      // Exact 3-row mixed-date cycle test:
      // A: 2026-12-22 (updatedAt 1), B: 2026-12-21 (updatedAt 3), C: Dec 20, 2026 (updatedAt 2).
      owner.sends(view.publishRunScorecard, {
        id: "row-a",
        track: "s2",
        runLabel: "S2 Latest ISO",
        date: "2026-12-22",
        updatedAt: 1,
      }),
      owner.sends(view.publishRunScorecard, {
        id: "row-c",
        track: "s2",
        runLabel: "S2 Freeform",
        date: "Dec 20, 2026",
        updatedAt: 2,
      }),
      owner.sends(view.publishRunScorecard, {
        id: "row-b",
        track: "s2",
        runLabel: "S2 Older ISO",
        date: "2026-12-21",
        updatedAt: 3,
      }),
      // Strict total order must render exactly ONE latest card (Row A) — no A > B > C > A cycle.
      owner.sees(control("status", "Latest s2 run", view).count, 1),
      owner.sees(
        control("status", "Latest s2 run", view).textContent,
        "S2 Latest ISO (2026-12-22)",
      ),
      owner.sees(
        button("Toggle s2 run history", view).textContent,
        "Earlier runs (2)",
      ),
      // Clicking the history button expands the remaining 2 earlier cards.
      owner.presses(button("Toggle s2 run history", view)),
      owner.sees(view.expandedScorecardTrack, "s2"),
      owner.sees(control("note", "Earlier s2 run", view).count, 2),
      owner.presses(button("Toggle s2 run history", view)),
      owner.sees(view.expandedScorecardTrack, ""),
      owner.sees(control("note", "Earlier s2 run", view).count, 0),
      // Read-only viewers can also expand history locally without mutating the owner's view.
      reader.presses(button("Toggle s2 run history", view)),
      reader.sees(view.expandedScorecardTrack, "s2"),
      reader.sees(control("note", "Earlier s2 run", view).count, 2),
      owner.sees(view.expandedScorecardTrack, ""),
    ];
  },
);
