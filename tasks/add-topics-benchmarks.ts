/**
 * Adds the Topics page timings to a `deno bench --json` report, so that the
 * dashboard charts them among the other benchmarks.
 *
 *     deno run --allow-read --allow-write tasks/add-topics-benchmarks.ts \
 *       topics.jsonl bench-results/results.json
 *
 * The first file is a history that `deno task bench-row-demos` wrote; its last
 * record is the one read. The report is replaced only when the dashboard can
 * read the result.
 */

import { z } from "zod";

import {
  type Bench,
  benchmarkReportProblem,
} from "../dashboard/bench-report.ts";

const ORIGIN = new URL(
  "../runtime/client/scripts/bench-demos.ts",
  import.meta.url,
).href;

// The group and the name identify a chart series. The end of the name gives the
// generated board and the connection, so a change to either starts a new series.
// The timings of the web page load the web shell. The other times come from the
// benchmark's own test page. `shellFirst` and `cold` open the board on a server
// that has just started. `saveAlone` uses no simulated connection.
const actions = {
  shellFirst: "open the board in the web page, server just started",
  shellOpen: "open the board in the web page, second visit",
  shellQuiet: "open the board in the web page, unused for 33 seconds",
  cold: "open the board in the test page, server just started",
  openWarm: "open the board in the test page, server already running",
  reload: "reload the board in the test page",
  switchCold: "open the largest topic in the list",
  switchNext: "open the next largest topic in the list",
  search: "search the board for a word",
  shellSwitch: "open the largest topic in the list in the web page",
  shellSave: "save a comment in the web page",
  "commentNext.local":
    "save a comment in the test page, second person on the same topic",
  "commentThird.local":
    "save a comment in the test page, second and third person on the same topic",
  saveAlone: "save a comment without a page",
};

const recordSchema = z.object({
  rttMs: z.number(),
  mbps: z.number(),
  snapshot: z.object({ generated: z.string() }),
  browser: z.record(z.string(), z.unknown()),
});

const timingSchema = z.object({
  minMs: z.number().positive(),
  avgMs: z.number().positive(),
  p75Ms: z.number().positive(),
  maxMs: z.number().positive(),
});

/** Returns the page's timings in `record` as entries of a bench report. */
export function topicsBenches(record: unknown, size: number): Bench[] {
  const { rttMs, mbps, snapshot, browser } = recordSchema.parse(record);
  return Object.entries(actions).map(([action, name]) => {
    const key = `${rttMs}ms-${mbps}mbps.topics.scale.${size}.${action}`;
    if (!browser[key]) throw new Error("Missing timing " + key);
    const { minMs, avgMs, p75Ms, maxMs } = timingSchema.parse(browser[key]);
    const max = maxMs * 1e6;
    const connection = action === "saveAlone"
      ? "no network delay"
      : `${rttMs} ms round trip, ${mbps} Mbit/s`;
    return {
      origin: ORIGIN,
      group: "topics page",
      name: `${name} (${size} topics like ${snapshot.generated}, ` +
        `${connection})`,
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
  });
}

/**
 * Adds `benches` to the report and returns the new one. Throws when the
 * dashboard cannot read the result.
 */
export function addBenches(benches: Bench[], report: string): string {
  const data = JSON.parse(report);
  data.benches = [...data.benches, ...benches];
  const text = JSON.stringify(data, null, 2) + "\n";
  const problem = benchmarkReportProblem(text);
  if (problem !== undefined) throw new Error(problem);
  return text;
}

/** Adds the last record of `history` to the report and returns the new one. */
export function addTopicsBenches(
  history: string,
  report: string,
  size: number,
): string {
  const record = JSON.parse(history.trim().split("\n").at(-1)!);
  return addBenches(topicsBenches(record, size), report);
}

if (import.meta.main) {
  const [history, report] = Deno.args;
  if (!history || !report) {
    console.error(
      "usage: add-topics-benchmarks.ts <topics.jsonl> <results.json>",
    );
    Deno.exit(2);
  }
  const text = addTopicsBenches(
    Deno.readTextFileSync(history),
    Deno.readTextFileSync(report),
    4800,
  );
  Deno.writeTextFileSync(report, text);
}
