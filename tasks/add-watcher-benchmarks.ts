/**
 * Adds the times of an edit that many people watch to a `deno bench --json`
 * report, so that the dashboard charts them among the other benchmarks.
 *
 *     deno run --allow-env --allow-read --allow-write \
 *       tasks/add-watcher-benchmarks.ts watchers.json bench-results/results.json
 *
 * The first file is one that `deno task bench-watchers --output` wrote. The
 * report is replaced only when the dashboard can read the result.
 */

import type { Bench } from "../dashboard/bench-report.ts";
import { addBenches } from "./add-topics-benchmarks.ts";
import { figureBench } from "./add-topics-engine-benchmarks.ts";
import { recordSchema } from "../runtime/client/scripts/bench-watchers.ts";

const ORIGIN = new URL(
  "../runtime/client/scripts/bench-watchers.ts",
  import.meta.url,
).href;

// The group and the name identify a chart series, so changing one starts a new
// series. The end of the name gives the generated data.
const names = {
  saved: "save an edit of a shared note",
  seen: "show an edit of a shared note to everybody",
};

/** Returns the times that `bench-watchers` wrote as entries of a report. */
export function watcherBenches(record: unknown): Bench[] {
  const { data, times } = recordSchema.parse(record);
  return times.flatMap((timed) =>
    (["saved", "seen"] as const).map((end) => {
      const ms = timed[end].map((s) => s.ms).toSorted((a, b) => a - b);
      return figureBench({
        origin: ORIGIN,
        group: "many watchers",
        name: `${names[end]}, ${timed.watchers} watchers (${data})`,
      }, {
        min_ms: ms[0],
        mean_ms: ms.reduce((sum, value) => sum + value, 0) / ms.length,
        p75_ms: ms[Math.ceil(ms.length * 0.75) - 1],
        p99_ms: ms[Math.ceil(ms.length * 0.99) - 1],
        max_ms: ms[ms.length - 1],
      });
    })
  );
}

if (import.meta.main) {
  const [timings, report] = Deno.args;
  if (!timings || !report) {
    console.error(
      "usage: add-watcher-benchmarks.ts <times.json> <results.json>",
    );
    Deno.exit(2);
  }
  const text = addBenches(
    watcherBenches(JSON.parse(Deno.readTextFileSync(timings))),
    Deno.readTextFileSync(report),
  );
  Deno.writeTextFileSync(report, text);
}
