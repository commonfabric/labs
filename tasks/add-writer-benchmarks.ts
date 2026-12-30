/**
 * Adds the times of several people writing at once to a `deno bench --json`
 * report, so that the dashboard charts them among the other benchmarks.
 *
 *     deno run --allow-read --allow-write tasks/add-writer-benchmarks.ts \
 *       writers.json bench-results/results.json
 *
 * The first file is one that `deno task bench-writers --output` wrote. The
 * report is replaced only when the dashboard can read the result.
 */

import { z } from "zod";

import type { Bench } from "../dashboard/bench-report.ts";
import { addBenches } from "./add-topics-benchmarks.ts";
import { figureBench } from "./add-topics-engine-benchmarks.ts";

const ORIGIN = new URL(
  "../runtime/client/scripts/bench-writers.ts",
  import.meta.url,
).href;

// The group and the name identify a chart series, so changing one starts a new
// series. The end of the name gives the generated data and the connection.
const names = {
  votes: {
    saved: "ten people cast 100 votes at once in Lunch Poll, all saved",
    seen:
      "ten people cast 100 votes at once in Lunch Poll, all seen by another",
  },
  messages: {
    sent: "four people send eight FabriChat messages at once, " +
      "each seen by its author",
    seen: "four people send eight FabriChat messages at once, " +
      "all seen by another person",
  },
  edits: {
    saved: "save an edit while people steadily edit shared notes",
    seen: "see another person's edit while people steadily edit shared notes",
  },
};

const samplesSchema = z.array(z.object({ ms: z.number().positive() })).min(1);

const recordSchema = z.object({
  data: z.string(),
  connection: z.object({ rtt: z.number(), mbps: z.number() }),
  steady: z.object({ notes: z.number(), editsPerSecond: z.number() }),
  times: z.record(z.string(), z.record(z.string(), samplesSchema)),
});

/** Returns the times that `bench-writers` wrote as entries of a report. */
export function writerBenches(record: unknown): Bench[] {
  const { data, connection: { rtt, mbps }, steady, times } = recordSchema
    .parse(record);
  const link = `${rtt} ms round trip, ${mbps} Mbit/s`;
  const rate =
    `${steady.editsPerSecond} edits a second in ${steady.notes} notes`;
  return Object.entries(names).flatMap(([load, ends]) =>
    Object.entries(ends).map(([end, name]) => {
      const samples = times[load]?.[end];
      if (!samples) throw new Error(`Missing timing ${load}.${end}`);
      const ms = samples.map((s) => s.ms).toSorted((a, b) => a - b);
      const max = ms[ms.length - 1];
      return figureBench({
        origin: ORIGIN,
        group: "several writers",
        name: `${name} (${data}, ${load === "edits" ? rate : link})`,
      }, {
        min_ms: ms[0],
        mean_ms: ms.reduce((sum, value) => sum + value, 0) / ms.length,
        p75_ms: ms[Math.ceil(ms.length * 0.75) - 1],
        p99_ms: ms[Math.ceil(ms.length * 0.99) - 1],
        max_ms: max,
      });
    })
  );
}

if (import.meta.main) {
  const [timings, report] = Deno.args;
  if (!timings || !report) {
    console.error(
      "usage: add-writer-benchmarks.ts <times.json> <results.json>",
    );
    Deno.exit(2);
  }
  const text = addBenches(
    writerBenches(JSON.parse(Deno.readTextFileSync(timings))),
    Deno.readTextFileSync(report),
  );
  Deno.writeTextFileSync(report, text);
}
