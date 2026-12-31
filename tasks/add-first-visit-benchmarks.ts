/**
 * Adds the times of a person's first visit to a `deno bench --json` report, so
 * that the dashboard charts them among the other benchmarks.
 *
 *     deno run --allow-read --allow-write tasks/add-first-visit-benchmarks.ts \
 *       first-visit.json bench-results/results.json
 *
 * The first file is one that `deno task bench-first-visit --output` wrote. The
 * report is replaced only when the dashboard can read the result.
 */

import { z } from "zod";

import type { Bench } from "../dashboard/bench-report.ts";
import { sampleResult, samplesSchema } from "./add-app-benchmarks.ts";
import { addBenches } from "./add-topics-benchmarks.ts";

const ORIGIN = new URL(
  "../runtime/client/scripts/bench-first-visit.ts",
  import.meta.url,
).href;

// The group and the name identify a chart series, so changing one starts a new
// series. The end of the name gives the visit's data and the connection.
const names = {
  open: "open the site in an empty browser",
  home: "create an identity and its Home",
  profile: "create a profile",
  name: "save the name of a profile",
  room: "create a first FabriChat room",
  enter: "open a first FabriChat room",
};

const recordSchema = z.object({
  data: z.string(),
  connection: z.object({ rtt: z.number(), mbps: z.number() }),
  times: z.record(z.string(), samplesSchema),
});

/** Returns the times in `record` as entries of a bench report. */
export function firstVisitBenches(record: unknown): Bench[] {
  const { data, connection: { rtt, mbps }, times } = recordSchema.parse(record);
  return Object.entries(names).map(([step, name]) => {
    const samples = times[step];
    if (!samples) throw new Error("Missing timing " + step);
    return {
      origin: ORIGIN,
      group: "first visit",
      name: `${name} (${data}, ${rtt} ms round trip, ${mbps} Mbit/s)`,
      results: [sampleResult(samples)],
    };
  });
}

if (import.meta.main) {
  const [timings, report] = Deno.args;
  if (!timings || !report) {
    console.error(
      "usage: add-first-visit-benchmarks.ts <first-visit.json> <results.json>",
    );
    Deno.exit(2);
  }
  const text = addBenches(
    firstVisitBenches(JSON.parse(Deno.readTextFileSync(timings))),
    Deno.readTextFileSync(report),
  );
  Deno.writeTextFileSync(report, text);
}
