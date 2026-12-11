/** Reports a row for each server target at each unrelated-history size. */

import { toFileUrl } from "@std/path";

import { checkCommit } from "./cfc-commit.ts";
import { graphWalk } from "./graph-walk.ts";
import { type ControlRow, report, sampleCount, unavailable } from "./report.ts";

const historySizes = [100, 1_000, 10_000];

const unsupported = [
  [
    "event-handler-cfc-incremental-step",
    "failed",
    "The pre-commit hook observes an entire sealed wave. This runner has no isolated measurement of the handler, CFC check, and one incremental derivation.",
  ],
  [
    "event-through-durable-commit",
    "failed",
    "Memory v2 uses WAL with synchronous=NORMAL for ordinary commits. It has no stable-media sync on this path.",
  ],
  [
    "concurrent-100-through-durable-commit",
    "failed",
    "Ordinary event commits use WAL with synchronous=NORMAL. The serving loop cannot attest stable-media sync for the full conflict-free burst.",
  ],
  [
    "maintained-window-50",
    "failed",
    "Serving demand maintains graph documents. A native read-only server endpoint returning the same authorization-filtered 50-row view is absent.",
  ],
  [
    "maintained-board-summary-200",
    "failed",
    "Today's Topics board derives cards from a reactive graph and renders them through a client. The maintained graph snapshot is not the authorized derived board summary.",
  ],
  [
    "parked-view-current",
    "no_counterpart",
    "There is no persisted parked-view state and position that can answer currency without reading inputs.",
  ],
  [
    "parked-view-catch-up-50-of-10000",
    "no_counterpart",
    "There is no persisted parked-view state with a change index for the view's relevant commits.",
  ],
  [
    "cold-view-1000",
    "no_counterpart",
    "The view evaluator uses reactive runtime state. It has no one-shot view execution contract that guarantees no retained operator state, subscription, or write.",
  ],
  [
    "wake-parked-space",
    "failed",
    "Serving-loop parking can dispose a runtime while the memory server still retains the SQLite engine. Session admission opens the engine before the first authorized read.",
  ],
  [
    "join-two-spaces",
    "failed",
    "The runtime can follow cross-space cell links. The memory server graph operation terminates at a cross-space link, so an authorized no-client two-space result is unavailable at that entry point.",
  ],
  [
    "rule-across-spaces-both-durable",
    "failed",
    "Cross-space reactive consequences exist, but ordinary wave and user commits do not expose a stable-media acknowledgment for both spaces.",
  ],
  [
    "summary-100-spaces",
    "failed",
    "Direct memory-server reads can fan out to 100 spaces, but return stored documents or graph snapshots. They do not evaluate and authorize a derived summary for a viewer.",
  ],
  [
    "summary-100-parked-spaces",
    "failed",
    "Session admission opens the database, and the in-process memory server retains engines after serving runtimes park. No comparable authorized 100-space parked read is exposed.",
  ],
  [
    "remote-leased-mirror",
    "no_counterpart",
    "There is no leased remote projection with the specified revocation and currency contract.",
  ],
  [
    "remote-write-to-local-durable-update",
    "no_counterpart",
    "There is no server-to-server remote projection delta driving a local durable view or rule.",
  ],
  [
    "remote-read-1-to-20",
    "no_counterpart",
    "There is no multi-hop remote-space read plan with a single parallel remote stage.",
  ],
  [
    "remote-read-parked-spaces",
    "no_counterpart",
    "There is no remote-space read plan that wakes each parked space and returns its projected result in one stage.",
  ],
  [
    "remote-fenced-commit",
    "no_counterpart",
    "There is no cross-server read-currency fence coupled to the local durable commit for this operation.",
  ],
] as const;

const noSearchOrMixed = [
  "text-search-cold",
  "text-search-maintained",
  "nearest-search-memory",
  "nearest-search-index",
  "event-writing-text-and-vector",
  "mixed-list-cold",
  "mixed-list-cold-50-unseen-plans",
  "mixed-board-window",
  "mixed-board-wake",
  "mixed-board-retitle",
  "mixed-board-add-plan",
  "mixed-board-shared-edit",
];

if (import.meta.main) {
  const samples = sampleCount(Deno.args);
  const controls: ControlRow[] = [];
  for (const historyRows of historySizes) {
    const directory = await Deno.makeTempDir({ prefix: "cf-server-controls-" });
    try {
      const store = toFileUrl(directory + "/");
      for (
        const [target, run] of [
          ["cfc-check-800-reads-200-writes", checkCommit],
          ["two-hop-walk-2000", graphWalk],
        ] as const
      ) {
        try {
          const rows = await run(store, historyRows, samples);
          for (const row of Array.isArray(rows) ? rows : [rows]) {
            controls.push(row);
          }
        } catch (error) {
          controls.push({
            ...unavailable(target, "failed", String(error)),
            historyRows,
          });
        }
      }
    } finally {
      await Deno.remove(directory, { recursive: true });
    }
    for (const [target, status, reason] of unsupported) {
      controls.push({ ...unavailable(target, status, reason), historyRows });
    }
  }
  for (const [i, target] of noSearchOrMixed.entries()) {
    controls.push(unavailable(
      target,
      "no_counterpart",
      i < 5
        ? "The specified server search is absent (TGT-16)."
        : "The mixed-kind collection is absent (TGT-16).",
    ));
  }
  console.log(JSON.stringify(await report(controls)));
}
