/**
 * Times the Topics test page or web page of this checkout against a baseline
 * commit on the same machine, and fails when an action takes longer, or moves
 * more bytes over the socket, than the limits allow.
 */

import { parseArgs } from "@std/cli/parse-args";
import { join } from "@std/path";
import { z } from "zod";

import { minOf } from "@commonfabric/collections/math";

import baseline from "../bench/topics-timing-baseline.json" with {
  type: "json",
};
import {
  type Benchmark,
  guard,
  optionNames,
  readOptions,
  type Run,
  run,
} from "./bench-guard.ts";

const usage =
  `deno task bench-topics-guard [--baseline COMMIT] [--limit PERCENT]
  [--bytes-limit PERCENT] [--iterations 5] [--output FILE] [--report-only]
  [--web-page] [--finding FILE] [--passed COMMIT] [--search-minutes 190]

Compares this checkout with the commit in topics-timing-baseline.json. Each
version is built and run once untimed, then runs twice, in mirrored order. Its
lowest time and its lowest byte count are compared.
--web-page compares the page of the web shell in place of the test page, which
the benchmark still runs first.
--limit is the slowdown, in percent, that fails the run. --bytes-limit is the
growth in socket bytes that does, for every action. With --report-only either
one is printed and the run passes.
Otherwise a failed comparison is repeated once. With --finding, the actions that
fail again are written to FILE, with the commits that can hold the cause. The
search builds and times versions between the baseline and this checkout, first
the one that --passed names, and starts none that would exceed
--search-minutes. A single commit that is left is timed once more, with the
version before it. These two have time of their own.`;

/** The delay and rate at which opening a Topic takes as long as on Watershed. */
const rtt = 28, mbps = 15;

const size = 4800;

/**
 * The pages, with the compared actions of each. Times of writes vary too much
 * between runs to hold them to a limit.
 */
const pages = {
  test: {
    name: "Topics page",
    versionMinutes: 25,
    options: [],
    actions: {
      cold: "Open the board in a fresh browser",
      openWarm: "Open the board in a fresh browser, server already running",
      reload: "Reload the board",
      switchCold: "Open the largest Topic in the list",
      switchNext: "Open the next largest Topic",
      search: "Search",
    },
  },
  web: {
    name: "Topics web page",
    versionMinutes: 40,
    options: ["--shell"],
    actions: {
      shellFirst: "Open the board, server just started",
      shellOpen: "Open the board, second visit",
      shellQuiet: "Open the board, unused for 33 seconds",
      shellSwitch: "Open the largest Topic in the list",
    },
  },
};

type Page = keyof typeof pages;

const recordSchema = z.object({
  snapshot: z.object({ generated: z.string() }),
  browser: z.record(
    z.string(),
    z.object({
      medianMs: z.number().positive(),
      payloadBytes: z.number().positive(),
    }),
  ),
});

/** Reads the page's timed actions from a record of `bench-row-demos`. */
export function topicsRun(page: Page, record: unknown): Run {
  const { snapshot, browser } = recordSchema.parse(record);
  return {
    data: snapshot.generated,
    values: Object.fromEntries(
      Object.keys(pages[page].actions).map((action) => {
        const key = `${rtt}ms-${mbps}mbps.topics.scale.${size}.${action}`;
        const metric = browser[key];
        if (!metric) throw new Error("Missing timing " + key);
        return [action, { ms: metric.medianMs, bytes: metric.payloadBytes }];
      }),
    ),
  };
}

/** The comparison of one of the pages. */
export function topicsBenchmark(
  page: Page,
  limits: {
    ms: number;
    bytes: number;
    actionBytes?: Record<string, number>;
  },
  iterations: number,
): Benchmark {
  const { name, versionMinutes, options, actions } = pages[page];
  const measure = async (root: string, iterations: number) => {
    const temp = await Deno.makeTempDir({ prefix: "topics-guard-" });
    const history = join(temp, "history.jsonl");
    try {
      const benchmark = () =>
        run(root, Deno.execPath(), [
          "task",
          "bench-row-demos",
          ...["--suite", "topics", "--only", "browser"],
          ...["--topics-sizes", String(size), "--generated-only"],
          ...options,
          ...["--rtt-ms", String(rtt), "--mbps", String(mbps)],
          ...["--iterations", String(iterations), "--history", history],
        ]);
      // Its check of the network can fail by chance, so it gets a second try.
      await benchmark().catch((error) => {
        console.error(error);
        return benchmark();
      });
      const lines = (await Deno.readTextFile(history)).trim().split("\n");
      return topicsRun(page, JSON.parse(lines[lines.length - 1]));
    } finally {
      await Deno.remove(temp, { recursive: true });
    }
  };
  return {
    name,
    actions,
    measures: {
      ms: { name: "time", unit: "ms", limitPercent: limits.ms },
      bytes: {
        name: "socket bytes",
        unit: "B",
        limitPercent: limits.bytes,
        actionLimits: limits.actionBytes,
      },
    },
    order: {
      baselineTurns: [true, false, false, true],
      // Other work on the machine only adds to a value.
      combine: minOf,
    },
    paths: [
      ".",
      ...["docs", "dashboard", "skills", ".github", "*.md"]
        .map((path) => ":!" + path),
    ],
    versionMinutes,
    // The first run after a build is slower, so it is discarded.
    prepare: async (root) => void await measure(root, 1),
    programs: [(root) => measure(root, iterations)],
  };
}

async function main() {
  const flags = parseArgs(Deno.args, {
    string: [...optionNames, "limit", "bytes-limit", "iterations"],
    boolean: ["report-only", "web-page", "help"],
    unknown() {
      throw new Error(usage);
    },
  });
  if (flags.help) return console.log(usage);
  const options = readOptions(flags, baseline.commit);
  const bytesLimit = flags["bytes-limit"];
  const limits = {
    ms: Number(flags.limit ?? baseline.limitPercent),
    bytes: Number(bytesLimit ?? baseline.bytesLimitPercent),
  };
  const page = flags["web-page"] ? "web" : "test";
  const actionBytes = bytesLimit === undefined
    ? baseline.actionBytesLimitPercent[page]
    : undefined;
  const iterations = Number(flags.iterations ?? 5);
  if (
    !options ||
    !Object.values(limits).every((limit) => limit > 0 && limit < Infinity) ||
    !Number.isSafeInteger(iterations) || iterations < 1
  ) throw new Error(usage);
  await guard(
    topicsBenchmark(page, { ...limits, actionBytes }, iterations),
    options,
  );
}

if (import.meta.main) await main();
