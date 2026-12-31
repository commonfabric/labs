/**
 * Times FabriChat, Lunch Poll and Home, a new person's first visit, writes by
 * several people at once, and an edit that many people watch, against those of an
 * accepted version on the same machine. Fails when a step takes longer, or moves
 * more bytes, than the limits allow.
 */

import { parseArgs } from "@std/cli/parse-args";
import { join } from "@std/path";

import baseline from "../bench/apps-timing-baseline.json" with { type: "json" };
import {
  apps,
  type AppTimes,
  dataName,
  prepareApps,
  type Prepared,
  steps,
  timeApps,
  type Timed,
} from "./bench-apps.ts";
import {
  type Benchmark,
  guard,
  optionNames,
  readOptions,
  type Run,
  run,
} from "./bench-guard.ts";
import {
  type PreparedVisit,
  prepareVisit,
  timeVisits,
  visitSteps,
  type VisitTimes,
} from "./bench-first-visit.ts";
import { summarize } from "./bench-stats.ts";
import {
  dataName as watchersData,
  timeWatchersApart,
  watcherCounts,
  type WatcherTimes,
} from "./bench-watchers.ts";
import {
  dataName as writersData,
  type PreparedWriters,
  prepareWriters,
  timeWriters,
  type WriterTimes,
} from "./bench-writers.ts";

const usage = `deno task bench-apps-guard [--baseline COMMIT] [--limit PERCENT]
  [--bytes-limit PERCENT] [--iterations 7] [--output FILE] [--report-only]
  [--finding FILE] [--passed COMMIT] [--search-minutes 190]

Compares this checkout with the commit in apps-timing-baseline.json. Each version
is built and its apps are installed and filled once. Both versions then run at
the same moment, four times, and the middle of the four ratios is compared.
--limit is the slowdown, in percent, that fails the run. --bytes-limit is the
growth in bytes that does. With --report-only either one is printed and
the run passes.
Otherwise a failed comparison is repeated once. With --finding, the steps that
fail again are written to FILE, with the commits that can hold the cause. The
search builds and times versions between the baseline and this checkout, first
the one that --passed names, and starts none that would exceed
--search-minutes. A single commit that is left is timed once more, with the
version before it. These two have time of their own.`;

/** The edits that are timed for each number of watchers on each server. */
const watchedEdits = 30;

/**
 * How many servers time the watched edits in one run. On some machines a server
 * is faster or slower by a fifth for as long as it runs.
 */
const watchedServers = 3;

/** Names the generated data of all programs. */
const data = [dataName, writersData, watchersData].join(", ");

/** What a report calls each step of the apps. */
const appActions = Object.fromEntries(
  Object.entries(apps).flatMap(([name, { title, write }]) => [
    [
      `${name}.open`,
      // Signing in opens Home, so no later visit to it is the first one.
      `Open ${title}` +
      (name === "home" ? "" : " for the first time on a device"),
    ],
    [`${name}.reload`, `Reload ${title}`],
    [`${name}.author`, `See your own ${write} in ${title}`],
    [
      `${name}.other`,
      name === "home"
        ? `See your ${write} in ${title} on another device`
        : `See another person's ${write} in ${title}`,
    ],
  ]),
);

/** What a report calls each step of a first visit. */
const visitActions: Record<typeof visitSteps[number], string> = {
  open: "Open the site in an empty browser",
  home: "Create an identity and its Home",
  profile: "Create a profile",
  name: "Save the name of a profile",
  room: "Create a first FabriChat room",
  enter: "Open a first FabriChat room",
};

/** What a report calls each end of the writes by several people. */
const writeActions = {
  "votes.saved": "Save 100 votes that ten people cast at once in Lunch Poll",
  "votes.seen": "See 100 votes that ten people cast at once in Lunch Poll",
  "messages.sent":
    "See your own of eight messages that four people send at once in FabriChat",
  "messages.seen":
    "See eight messages that four other people send at once in FabriChat",
  "edits.saved": "Save an edit while people steadily edit 20 shared notes",
  "edits.seen":
    "See another person's edit while people steadily edit 20 shared notes",
};

/** What a report calls each end of an edit that many people watch. */
const watchActions = Object.fromEntries(
  watcherCounts.flatMap((count) => [
    [
      `watchers${count}.saved`,
      `Save an edit of a shared note that ${count} other people have open`,
    ],
    [
      `watchers${count}.seen`,
      `Show an edit of a shared note to all ${count} people who have it open`,
    ],
  ]),
);

/** What a report calls each step. The names identify the actions, so keep them. */
const actions = {
  ...appActions,
  ...Object.fromEntries(
    visitSteps.map((step) => ["visit." + step, visitActions[step]]),
  ),
  ...writeActions,
  ...watchActions,
};

/** The middle time and byte count of some samples. */
const middle = (samples: Timed[]) => ({
  ms: summarize(samples.map((s) => s.ms)).medianMs,
  bytes: summarize(samples.map((s) => s.bytes)).medianMs,
});

/** The middle time and byte count of each step of each app. */
export function appsRun(times: AppTimes): Run {
  return {
    data,
    values: Object.fromEntries(
      Object.entries(times).flatMap(([name, samples]) =>
        steps.map((step) => [`${name}.${step}`, middle(samples[step])])
      ),
    ),
  };
}

/** The middle time and byte count of each step of a first visit. */
export function visitRun(times: VisitTimes): Run {
  return {
    data,
    values: Object.fromEntries(
      visitSteps.map((step) => ["visit." + step, middle(times[step])]),
    ),
  };
}

/** The middle time and byte count of each end of one load of writes. */
export function writersRun<L extends keyof WriterTimes>(
  load: L,
  times: WriterTimes[L],
): Run {
  return {
    data,
    values: Object.fromEntries(
      Object.entries<Timed[]>(times).map((
        [end, samples],
      ) => [`${load}.${end}`, middle(samples)]),
    ),
  };
}

/**
 * The time and byte count of each end of the watched edits: the average over the
 * servers of the middle of each server's samples.
 */
export function watchersRun(servers: WatcherTimes[]): Run {
  const average = (samples: Timed[][]) => {
    const middles = samples.map(middle);
    const mean = (key: "ms" | "bytes") =>
      middles.reduce((sum, value) => sum + value[key], 0) / middles.length;
    return { ms: mean("ms"), bytes: mean("bytes") };
  };
  return {
    data,
    values: Object.fromEntries(
      servers[0].flatMap(({ watchers }, i) =>
        (["saved", "seen"] as const).map((end) => [
          `watchers${watchers}.${end}`,
          average(servers.map((times) => times[i][end])),
        ])
      ),
    ),
  };
}

const target = (root: string) => join(root, "runtime/core/target");

/** Builds `cf` and the web shell of the checkout at `root`. */
async function build(root: string, temp: string) {
  const { success } = await new Deno.Command("cargo", {
    args: [
      ...["build", "--release", "--locked", "--target-dir", target(root)],
      ...["--bin", "cf"],
    ],
    cwd: join(root, "runtime/core"),
    // Each version keeps its programs in its own checkout.
    env: { CARGO_BUILD_BUILD_DIR: target(root) },
    stdout: "inherit",
    stderr: "inherit",
  }).output();
  if (!success) throw new Error("cargo build failed");
  const assets = join(await Deno.makeTempDir({ dir: temp }), "assets");
  await run(root, Deno.execPath(), [
    ...["run", "-A", "--frozen", "runtime/shell/scripts/row-assets.ts"],
    ...["--out", assets],
  ]);
  return assets;
}

/** The comparison of the apps. `temp` holds the filled servers. */
export function appsBenchmark(
  limits: { ms: number; bytes: number },
  iterations: number,
  temp: string,
): Benchmark {
  const prepared = new Map<string, Prepared>();
  const visited = new Map<string, PreparedVisit>();
  const writers = new Map<string, PreparedWriters>();
  return {
    name: "Apps",
    actions,
    measures: {
      ms: { name: "time", unit: "ms", limitPercent: limits.ms },
      bytes: {
        name: "bytes",
        unit: "B",
        limitPercent: limits.bytes,
      },
    },
    order: { rounds: 4 },
    paths: [
      ".",
      ...["docs", "dashboard", "skills", ".github", "*.md"]
        .map((path) => ":!" + path),
    ],
    versionMinutes: 45,
    async prepare(root) {
      const version = {
        assets: await build(root, temp),
        binary: join(target(root), "release/cf"),
        patterns: join(root, "patterns"),
      };
      const filled = await prepareApps(version, temp);
      prepared.set(root, filled);
      visited.set(root, await prepareVisit(version, temp));
      writers.set(root, await prepareWriters(filled, temp));
    },
    programs: [
      async (root) => appsRun(await timeApps(prepared.get(root)!, iterations)),
      async (root) =>
        visitRun(await timeVisits(visited.get(root)!, iterations)),
      // Both versions start each load together, so that both time it while the
      // other one has the same work.
      ...(["votes", "messages", "edits"] as const).map(
        (load) => async (root: string) =>
          writersRun(
            load,
            await timeWriters(load, writers.get(root)!, iterations),
          ),
      ),
      async (root) => {
        const servers: WatcherTimes[] = [];
        for (let i = 0; i < watchedServers; i++) {
          servers.push(
            await timeWatchersApart(prepared.get(root)!.version, watchedEdits),
          );
        }
        return watchersRun(servers);
      },
    ],
  };
}

async function main() {
  const flags = parseArgs(Deno.args, {
    string: [...optionNames, "limit", "bytes-limit", "iterations"],
    boolean: ["report-only", "help"],
    unknown() {
      throw new Error(usage);
    },
  });
  if (flags.help) return console.log(usage);
  const options = readOptions(flags, baseline.commit);
  const limits = {
    ms: Number(flags.limit ?? baseline.limitPercent),
    bytes: Number(flags["bytes-limit"] ?? baseline.bytesLimitPercent),
  };
  const iterations = Number(flags.iterations ?? 7);
  if (
    !options ||
    !Object.values(limits).every((limit) => limit > 0 && limit < Infinity) ||
    !Number.isSafeInteger(iterations) || iterations < 1
  ) throw new Error(usage);
  const temp = await Deno.makeTempDir({ prefix: "bench-apps-guard-" });
  try {
    await guard(appsBenchmark(limits, iterations, temp), options);
  } finally {
    await Deno.remove(temp, { recursive: true });
  }
}

if (import.meta.main) await main();
