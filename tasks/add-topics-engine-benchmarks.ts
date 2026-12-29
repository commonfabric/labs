/**
 * Adds timings of the Topics engine to a `deno bench --json` report, so that
 * the dashboard charts them among the other benchmarks.
 *
 *     deno run --allow-read --allow-write \
 *       tasks/add-topics-engine-benchmarks.ts \
 *       topics-figures.jsonl bench-results/results.json
 *
 * The first file is the output of the `topics-figures` measurement in
 * `runtime/core/workloads/topics`. The report is replaced only when it gains
 * every charted timing and the dashboard can read the result.
 */

import { z } from "zod";

import type { Bench } from "../dashboard/bench-report.ts";
import { addBenches } from "./add-topics-benchmarks.ts";

const ORIGIN = new URL(
  "../runtime/core/workloads/topics/measure.rs",
  import.meta.url,
).href;

/** A chart's name, and the fields that pick its figure out of the output. */
interface Chart {
  name: string;
  figure: Record<string, string | number>;
}

const activityReads = {
  cold_woken: "wake the space and read the activity list",
  after_relevant_write: "read the activity list after an edit",
  first_other_viewer: "read the activity list as another viewer",
  repeated_identical: "read the activity list again",
};

// The name identifies a chart series, so changing one starts a new series. The
// activity list is charted at its smallest and largest sizes, which shows
// whether a read grows with the board. `parked_positions_unchanged` has no
// chart, because it takes about a microsecond and mostly measures the timer.
const charts: Chart[] = [
  ...[100, 1000, 10000].map((topics) => ({
    name: `search, ${topics} topics`,
    figure: { operation: "fts5_text_search", topics },
  })),
  {
    name: "edit a topic and read the activity list",
    figure: { operation: "durable_edit_and_window" },
  },
  {
    name: "file a topic and read the activity list",
    figure: { operation: "durable_create_and_window" },
  },
  {
    name: "save 100 topic edits in one batch and read the activity list",
    figure: { operation: "durable_100_event_batch_and_window" },
  },
  ...[20, 200, 2000].map((topics) => ({
    name: `join topics, comments and mentions, ${topics} of each`,
    figure: { operation: "two_hop_join_loaded_world", topics },
  })),
  ...[100, 1000, 10000].map((edits) => ({
    name: `catch up on 50 changes, ${edits} unrelated edits`,
    figure: {
      operation: "catch_up_50_parked_changes_and_window",
      unrelated_history: edits,
    },
  })),
  ...Object.entries(activityReads).flatMap(([read, name]) =>
    [100, 10000].map((size) => ({
      name: `${name}, ${size} topics, ${size} unrelated edits`,
      figure: {
        operation: "activity_window",
        read,
        topics: size,
        unrelated_history: size,
      },
    }))
  ),
];

/** The name of each chart. */
export const chartNames = charts.map(({ name }) => name);

const timingSchema = z.object({
  min_ms: z.number().positive(),
  mean_ms: z.number().positive(),
  p75_ms: z.number().positive(),
  p99_ms: z.number().positive(),
  max_ms: z.number().positive(),
});

/** Returns each chart's name with its record in the measurement's output. */
export function chartedFigures(
  output: string,
): { name: string; record: Record<string, unknown> }[] {
  const figures = output.trim().split("\n")
    .map((line) => JSON.parse(line) as Record<string, unknown>)
    .filter((record) => record.kind === "figure");
  return charts.map(({ name, figure }) => {
    const found = figures.filter((record) =>
      Object.entries(figure).every(([field, value]) => record[field] === value)
    );
    if (found.length !== 1) {
      throw new Error(
        `Expected one figure for "${name}", found ${found.length}`,
      );
    }
    return { name, record: found[0] };
  });
}

/**
 * Returns a figure that a Rust measurement printed as an entry of a bench
 * report. `origin`, `group` and `name` identify its chart.
 */
export function figureBench(
  { origin, group, name }: { origin: string; group: string; name: string },
  figure: Record<string, unknown>,
): Bench {
  const { min_ms, mean_ms, p75_ms, p99_ms, max_ms } = timingSchema.parse(
    figure,
  );
  const max = max_ms * 1e6;
  return {
    origin,
    group,
    name,
    results: [{
      // Too few samples are taken for the highest percentiles to differ.
      ok: {
        min: min_ms * 1e6,
        avg: mean_ms * 1e6,
        p75: p75_ms * 1e6,
        p99: p99_ms * 1e6,
        p995: max,
        p999: max,
        max,
      },
    }],
  };
}

/** Returns the charted timings in `output` as entries of a bench report. */
export function topicsEngineBenches(output: string): Bench[] {
  return chartedFigures(output).map(({ name, record }) =>
    figureBench({ origin: ORIGIN, group: "topics engine", name }, record)
  );
}

if (import.meta.main) {
  const [output, report] = Deno.args;
  if (!output || !report) {
    console.error(
      "usage: add-topics-engine-benchmarks.ts <topics-figures.jsonl> " +
        "<results.json>",
    );
    Deno.exit(2);
  }
  const text = addBenches(
    topicsEngineBenches(Deno.readTextFileSync(output)),
    Deno.readTextFileSync(report),
  );
  Deno.writeTextFileSync(report, text);
}
