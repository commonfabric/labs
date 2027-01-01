/**
 * Adds timings of the information-flow check to a `deno bench --json` report, so
 * that the dashboard charts them among the other benchmarks.
 *
 *     deno run --allow-read --allow-write tasks/add-label-check-benchmarks.ts \
 *       labels.jsonl bench-results/results.json
 *
 * The first file is the output of the `labels` workload of the `gate-a` program
 * in `runtime/core/workloads`. The report is replaced only when it gains the
 * timing for each number of labels and the dashboard can read the result.
 */

import type { Bench } from "../dashboard/bench-report.ts";
import { addBenches } from "./add-topics-benchmarks.ts";
import { figureBench } from "./add-topics-engine-benchmarks.ts";

const ORIGIN = new URL(
  "../runtime/core/workloads/document_control/harness/labels.rs",
  import.meta.url,
).href;

/** The numbers of different labels that are timed. */
export const labelCounts = [10, 100, 1000];

/**
 * Names the timing of a commit that reads rows with `labels` different labels.
 * The name identifies a chart series, so changing it starts a new series.
 */
export function timingName(labels: number): string {
  return `check a commit that reads 1000 rows, ${labels} different labels`;
}

/** Returns the timings in `output` as entries of a bench report. */
export function labelCheckBenches(output: string): Bench[] {
  const figures = output.trim().split("\n")
    .map((line) => JSON.parse(line) as Record<string, unknown>);
  return labelCounts.map((labels) => {
    const name = timingName(labels);
    const found = figures.filter(({ operation, size, rows_checked }) =>
      operation === "commit" && size === labels && rows_checked === 1000
    );
    if (found.length !== 1) {
      throw new Error(
        `Expected one figure for "${name}", found ${found.length}`,
      );
    }
    return figureBench(
      { origin: ORIGIN, group: "information-flow check", name },
      found[0],
    );
  });
}

if (import.meta.main) {
  const [output, report] = Deno.args;
  if (!output || !report) {
    console.error(
      "usage: add-label-check-benchmarks.ts <labels.jsonl> <results.json>",
    );
    Deno.exit(2);
  }
  const text = addBenches(
    labelCheckBenches(Deno.readTextFileSync(output)),
    Deno.readTextFileSync(report),
  );
  Deno.writeTextFileSync(report, text);
}
