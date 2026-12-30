/**
 * Adds the times of FabriChat, Lunch Poll and Home to a `deno bench --json`
 * report, so that the dashboard charts them among the other benchmarks.
 *
 *     deno run --allow-read --allow-write tasks/add-app-benchmarks.ts \
 *       apps.json bench-results/results.json
 *
 * The first file is one that `deno task bench-apps --output` wrote. The report
 * is replaced only when the dashboard can read the result.
 */

import { z } from "zod";

import type { Bench } from "../dashboard/bench-report.ts";
import { addBenches } from "./add-topics-benchmarks.ts";

const ORIGIN = new URL(
  "../runtime/client/scripts/bench-apps.ts",
  import.meta.url,
).href;

// The group and the name identify a chart series, so changing one starts a new
// series. The end of the name gives the generated data and the connection.
const names = {
  fabrichat: {
    open: "open FabriChat, first visit on a device",
    reload: "reload FabriChat",
    author: "send a FabriChat message, seen by its author",
    other: "send a FabriChat message, seen by another person",
  },
  lunchPoll: {
    open: "open Lunch Poll, first visit on a device",
    reload: "reload Lunch Poll",
    author: "vote in Lunch Poll, seen by the voter",
    other: "vote in Lunch Poll, seen by another person",
  },
  home: {
    open: "open Home",
    reload: "reload Home",
    author: "add a space label in Home, seen on the same device",
    other: "add a space label in Home, seen on another device",
  },
};

/** The samples of one step of a page benchmark. */
export const samplesSchema = z.array(z.object({ ms: z.number().positive() }))
  .min(1);

const recordSchema = z.object({
  data: z.string(),
  connection: z.object({ rtt: z.number(), mbps: z.number() }),
  times: z.record(z.string(), z.record(z.string(), samplesSchema)),
});

/** Summarizes samples as the result of one benchmark in a bench report. */
export function sampleResult(samples: z.infer<typeof samplesSchema>) {
  const ns = samples.map(({ ms }) => ms * 1e6).toSorted((a, b) => a - b);
  const max = ns[ns.length - 1];
  return {
    // Too few samples are taken for the highest percentiles to differ.
    ok: {
      min: ns[0],
      avg: ns.reduce((sum, value) => sum + value, 0) / ns.length,
      p75: ns[Math.ceil(ns.length * 0.75) - 1],
      p99: max,
      p995: max,
      p999: max,
      max,
    },
  };
}

/** Returns the times in `record` as entries of a bench report. */
export function appBenches(record: unknown): Bench[] {
  const { data, connection: { rtt, mbps }, times } = recordSchema.parse(record);
  return Object.entries(names).flatMap(([app, steps]) =>
    Object.entries(steps).map(([step, name]) => {
      const samples = times[app]?.[step];
      if (!samples) throw new Error(`Missing timing ${app}.${step}`);
      return {
        origin: ORIGIN,
        group: "apps",
        name: `${name} (${data}, ${rtt} ms round trip, ${mbps} Mbit/s)`,
        results: [sampleResult(samples)],
      };
    })
  );
}

if (import.meta.main) {
  const [timings, report] = Deno.args;
  if (!timings || !report) {
    console.error("usage: add-app-benchmarks.ts <apps.json> <results.json>");
    Deno.exit(2);
  }
  const text = addBenches(
    appBenches(JSON.parse(Deno.readTextFileSync(timings))),
    Deno.readTextFileSync(report),
  );
  Deno.writeTextFileSync(report, text);
}
