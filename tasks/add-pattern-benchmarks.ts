/**
 * Adds timings of compiling, checking and installing patterns to a
 * `deno bench --json` report, so that the dashboard charts them among the other
 * benchmarks.
 *
 *     deno run --allow-read --allow-write tasks/add-pattern-benchmarks.ts \
 *       patterns.json bench-results/results.json
 *
 * The first file is one that `deno task bench-patterns --output` wrote. The
 * report is replaced only when the dashboard can read the result.
 */

import { z } from "zod";

import type { Bench } from "../dashboard/bench-report.ts";
import { addBenches } from "./add-topics-benchmarks.ts";

const ORIGIN = new URL(
  "../runtime/client/scripts/bench-patterns.ts",
  import.meta.url,
).href;

const timingSchema = z.object({
  minMs: z.number().positive(),
  avgMs: z.number().positive(),
  p75Ms: z.number().positive(),
  maxMs: z.number().positive(),
});

const patternSchema = z.object({
  entry: z.string(),
  compile: timingSchema,
  check: timingSchema,
  install: timingSchema,
});

const recordSchema = z.object({
  patterns: z.object({ small: patternSchema, large: patternSchema }),
});

/**
 * Names the timing of a step with a pattern. The name identifies a chart series,
 * so changing one starts a new series. It has the pattern's path, because
 * another pattern's timings are not comparable.
 */
export function timingName(step: string, size: string, entry: string) {
  return `${step} a ${size} pattern, ${entry}`;
}

/** Returns the timings in `record` as entries of a bench report. */
export function patternBenches(record: unknown): Bench[] {
  const { patterns } = recordSchema.parse(record);
  return Object.entries(patterns).flatMap(([size, { entry, ...steps }]) =>
    Object.entries(steps).map(([step, { minMs, avgMs, p75Ms, maxMs }]) => {
      const max = maxMs * 1e6;
      return {
        origin: ORIGIN,
        group: "patterns",
        name: timingName(step, size, entry),
        results: [{
          // Too few samples are taken for the highest percentiles to differ.
          ok: {
            min: minMs * 1e6,
            avg: avgMs * 1e6,
            p75: p75Ms * 1e6,
            p99: max,
            p995: max,
            p999: max,
            max,
          },
        }],
      };
    })
  );
}

if (import.meta.main) {
  const [timings, report] = Deno.args;
  if (!timings || !report) {
    console.error(
      "usage: add-pattern-benchmarks.ts <patterns.json> <results.json>",
    );
    Deno.exit(2);
  }
  const text = addBenches(
    patternBenches(JSON.parse(Deno.readTextFileSync(timings))),
    Deno.readTextFileSync(report),
  );
  Deno.writeTextFileSync(report, text);
}
