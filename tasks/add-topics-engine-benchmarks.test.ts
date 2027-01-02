import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { benchKey } from "../dashboard/bench-report.ts";
import { topicsEngineBenches } from "./add-topics-engine-benchmarks.ts";

describe("add-topics-engine-benchmarks", () => {
  const sizes = [100, 1000, 10000];
  const reads = [
    "cold_woken",
    "after_relevant_write",
    "first_other_viewer",
    "repeated_identical",
  ];
  const timing = {
    kind: "figure",
    min_ms: 1,
    mean_ms: 2.5,
    p75_ms: 3,
    p99_ms: 4,
    max_ms: 5,
  };
  const figures = [
    ...sizes.map((topics) => ({ operation: "fts5_text_search", topics })),
    { operation: "durable_edit_and_window" },
    { operation: "durable_create_and_window" },
    { operation: "durable_100_event_batch_and_window" },
    ...[20, 200, 2000].map((topics) => ({
      operation: "two_hop_join_loaded_world",
      topics,
    })),
    ...sizes.flatMap((unrelated_history) => [
      { operation: "parked_positions_unchanged", unrelated_history },
      { operation: "catch_up_50_parked_changes_and_window", unrelated_history },
    ]),
    ...reads.flatMap((read) =>
      sizes.flatMap((topics) =>
        sizes.map((unrelated_history) => ({
          operation: "activity_window",
          read,
          topics,
          unrelated_history,
        }))
      )
    ),
  ].map((figure) => ({ ...timing, ...figure }));

  /** The measurement's output, with `records` between its other lines. */
  function output(records: object[]): string {
    return [{ kind: "metadata" }, ...records, { kind: "completion" }]
      .map((record) => JSON.stringify(record) + "\n").join("");
  }

  describe("topicsEngineBenches()", () => {
    it("returns the charted timings in nanoseconds", () => {
      const benches = topicsEngineBenches(output(figures));
      const search = benches.find(({ name }) => name === "search, 1000 topics");
      expect(search?.results).toEqual([{
        ok: {
          min: 1e6,
          avg: 2.5e6,
          p75: 3e6,
          p99: 4e6,
          p995: 5e6,
          p999: 5e6,
          max: 5e6,
        },
      }]);
    });

    it("files each timing under a key that the dashboard's history holds", () => {
      const file = "runtime/core/workloads/topics/measure.rs > topics engine/";
      expect(topicsEngineBenches(output(figures)).map(benchKey)).toEqual([
        "search, 100 topics",
        "search, 1000 topics",
        "search, 10000 topics",
        "edit a topic and read the activity list",
        "file a topic and read the activity list",
        "save 100 topic edits in one batch and read the activity list",
        "join topics, comments and mentions, 20 of each",
        "join topics, comments and mentions, 200 of each",
        "join topics, comments and mentions, 2000 of each",
        "catch up on 50 changes, 100 unrelated edits",
        "catch up on 50 changes, 1000 unrelated edits",
        "catch up on 50 changes, 10000 unrelated edits",
        "wake the space and read the activity list, " +
        "100 topics, 100 unrelated edits",
        "wake the space and read the activity list, " +
        "10000 topics, 10000 unrelated edits",
        "read the activity list after an edit, " +
        "100 topics, 100 unrelated edits",
        "read the activity list after an edit, " +
        "10000 topics, 10000 unrelated edits",
        "read the activity list as another viewer, " +
        "100 topics, 100 unrelated edits",
        "read the activity list as another viewer, " +
        "10000 topics, 10000 unrelated edits",
        "read the activity list again, 100 topics, 100 unrelated edits",
        "read the activity list again, 10000 topics, 10000 unrelated edits",
      ].map((name) => file + name));
    });

    it("throws when a charted timing is missing", () => {
      const rest = figures.filter(({ operation }) =>
        operation !== "durable_create_and_window"
      );
      expect(() => topicsEngineBenches(output(rest))).toThrow(
        'Expected one figure for "file a topic and read the activity list", ' +
          "found 0",
      );
    });
  });
});
