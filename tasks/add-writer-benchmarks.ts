/**
 * Adds the times of several people writing at once to a `deno bench --json`
 * report, so that the dashboard charts them among the other benchmarks.
 *
 *     deno run --allow-read --allow-write tasks/add-writer-benchmarks.ts \
 *       bursts writers.json bench-results/results.json
 *     deno run --allow-read --allow-write tasks/add-writer-benchmarks.ts \
 *       steady steady.json bench-results/results.json
 *
 * The first file is one that `deno task bench-writers --output` or
 * `deno task bench-steady-load --output` wrote. The report is replaced only when
 * the dashboard can read the result.
 */

import { z } from "zod";

import type { Bench } from "../dashboard/bench-report.ts";
import { addBenches } from "./add-topics-benchmarks.ts";
import { figureBench } from "./add-topics-engine-benchmarks.ts";

const originOf = (script: string) =>
  new URL("../runtime/client/scripts/" + script, import.meta.url).href;

const group = "several writers";

// The group and the name identify a chart series, so changing one starts a new
// series. The end of the name gives the generated data and the connection.
const burstNames = {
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
};

const steadyNames = {
  saved: "save an edit under a steady load",
  seen: "see another person's edit under a steady load",
};

const samplesSchema = z.array(z.object({ ms: z.number().positive() })).min(1);

const burstsSchema = z.object({
  data: z.string(),
  connection: z.object({ rtt: z.number(), mbps: z.number() }),
  times: z.record(z.string(), z.record(z.string(), samplesSchema)),
});

/** Returns the times that `bench-writers` wrote as entries of a report. */
export function burstBenches(record: unknown): Bench[] {
  const { data, connection: { rtt, mbps }, times } = burstsSchema.parse(record);
  return Object.entries(burstNames).flatMap(([burst, ends]) =>
    Object.entries(ends).map(([end, name]) => {
      const samples = times[burst]?.[end];
      if (!samples) throw new Error(`Missing timing ${burst}.${end}`);
      const ms = samples.map((s) => s.ms).toSorted((a, b) => a - b);
      const max = ms[ms.length - 1];
      return figureBench({
        origin: originOf("bench-writers.ts"),
        group,
        name: `${name} (${data}, ${rtt} ms round trip, ${mbps} Mbit/s)`,
      }, {
        min_ms: ms[0],
        mean_ms: ms.reduce((sum, value) => sum + value, 0) / ms.length,
        p75_ms: ms[Math.ceil(ms.length * 0.75) - 1],
        p99_ms: max,
        max_ms: max,
      });
    })
  );
}

const distributionSchema = z.object({
  min: z.number(),
  mean: z.number(),
  p75: z.number(),
  p99: z.number(),
  max: z.number(),
});

const steadySchema = z.object({
  load: z.object({
    people: z.number(),
    spaces: z.number(),
    editsPerSecond: z.number(),
  }),
  times: z.object({ saved: distributionSchema, seen: distributionSchema }),
});

/** Returns the times that `bench-steady-load` wrote as entries of a report. */
export function steadyBenches(record: unknown): Bench[] {
  const { load, times } = steadySchema.parse(record);
  const { people, spaces, editsPerSecond } = load;
  return (["saved", "seen"] as const).map((end) => {
    const { min, mean, p75, p99, max } = times[end];
    return figureBench({
      origin: originOf("bench-steady-load.ts"),
      group,
      name: `${steadyNames[end]} (${editsPerSecond} edits a second, ` +
        `${spaces} notes, ${people} people)`,
    }, {
      min_ms: min,
      mean_ms: mean,
      p75_ms: p75,
      p99_ms: p99,
      max_ms: max,
    });
  });
}

const readers: Record<string, (record: unknown) => Bench[]> = {
  bursts: burstBenches,
  steady: steadyBenches,
};

if (import.meta.main) {
  const [kind, timings, report] = Deno.args;
  if (!Object.hasOwn(readers, kind ?? "") || !timings || !report) {
    console.error(
      "usage: add-writer-benchmarks.ts bursts|steady <times.json> <results.json>",
    );
    Deno.exit(2);
  }
  const text = addBenches(
    readers[kind](JSON.parse(Deno.readTextFileSync(timings))),
    Deno.readTextFileSync(report),
  );
  Deno.writeTextFileSync(report, text);
}
