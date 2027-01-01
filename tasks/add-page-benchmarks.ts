/**
 * Adds the times of opening pattern pages and pressing their controls to a
 * `deno bench --json` report, so that the dashboard charts them among the other
 * benchmarks.
 *
 *     deno run --allow-read --allow-write tasks/add-page-benchmarks.ts \
 *       pages.json bench-results/results.json
 *
 * The first file is one that `deno task bench-pages --output` wrote. The report
 * is replaced only when the dashboard can read the result.
 */

import { z } from "zod";

import type { Bench } from "../dashboard/bench-report.ts";
import { addBenches } from "./add-topics-benchmarks.ts";

const ORIGIN = new URL(
  "../runtime/client/scripts/bench-pages.ts",
  import.meta.url,
).href;

const timingSchema = z.object({
  minMs: z.number().positive(),
  avgMs: z.number().positive(),
  p75Ms: z.number().positive(),
  maxMs: z.number().positive(),
});

const recordSchema = z.object({
  times: z.record(
    z.string(),
    z.object({
      first: timingSchema,
      open: timingSchema,
      presses: z.record(
        z.string(),
        z.object({ first: timingSchema, last: timingSchema }),
      ),
    }),
  ),
});

function bench(name: string, timing: z.infer<typeof timingSchema>): Bench {
  const max = timing.maxMs * 1e6;
  return {
    origin: ORIGIN,
    group: "pages",
    name,
    results: [{
      // Too few samples are taken for the highest percentiles to differ.
      ok: {
        min: timing.minMs * 1e6,
        avg: timing.avgMs * 1e6,
        p75: timing.p75Ms * 1e6,
        p99: max,
        p995: max,
        p999: max,
        max,
      },
    }],
  };
}

/**
 * Returns the times in `record` as entries of a bench report. The name
 * identifies a chart series, so changing one starts a new series.
 */
export function pageBenches(record: unknown): Bench[] {
  return Object.entries(recordSchema.parse(record).times).flatMap(
    ([page, { first, open, presses }]) => [
      bench(`open ${page}, server just started`, first),
      bench(`open ${page}`, open),
      ...Object.entries(presses).flatMap(([press, times]) => [
        bench(`press "${press}" in ${page}, first change`, times.first),
        bench(`press "${press}" in ${page}, last change`, times.last),
      ]),
    ],
  );
}

if (import.meta.main) {
  const [timings, report] = Deno.args;
  if (!timings || !report) {
    console.error("usage: add-page-benchmarks.ts <pages.json> <results.json>");
    Deno.exit(2);
  }
  const text = addBenches(
    pageBenches(JSON.parse(Deno.readTextFileSync(timings))),
    Deno.readTextFileSync(report),
  );
  Deno.writeTextFileSync(report, text);
}
