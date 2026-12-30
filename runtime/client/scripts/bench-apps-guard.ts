/**
 * Times FabriChat, Lunch Poll and Home in the web page of this checkout, and
 * writes by several people at once, against those of an accepted version on
 * the same machine. Fails when one takes longer, or moves more bytes over the
 * socket, than the limits allow.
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
} from "./bench-apps.ts";
import {
  type Benchmark,
  guard,
  optionNames,
  readOptions,
  type Run,
  run,
} from "./bench-guard.ts";
import { summarize } from "./bench-stats.ts";
import {
  dataName as writersData,
  type PreparedWriters,
  prepareWriters,
  timeWriters,
  type WriterTimes,
} from "./bench-writers.ts";

const usage = `deno task bench-apps-guard [--baseline COMMIT] [--limit PERCENT]
  [--bytes-limit PERCENT] [--iterations 7] [--output FILE] [--report-only]
  [--finding FILE] [--passed COMMIT] [--search-minutes 150]

Compares this checkout with the commit in apps-timing-baseline.json. Each version
is built and its apps are installed and filled once. Both versions then run at
the same moment, four times, and the middle of the four ratios is compared.
--limit is the slowdown, in percent, that fails the run. --bytes-limit is the
growth in socket bytes that does. With --report-only either one is printed and
the run passes.
Otherwise a failed comparison is repeated once. With --finding, the steps that
fail again are written to FILE, with the commits that can hold the cause. The
search builds and times versions between the baseline and this checkout, first
the one that --passed names, and starts none that would exceed --search-minutes.`;

/** Names the generated data of all programs. */
const data = `${dataName}, ${writersData}`;

/** What a report calls each step. The names identify the actions, so keep them. */
const actions = {
  ...Object.fromEntries(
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
  ),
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

/** The middle time and byte count of each end of the writes. */
export function writersRun(times: WriterTimes): Run {
  return {
    data,
    values: Object.fromEntries(
      Object.entries(times).flatMap(([load, ends]) =>
        Object.entries(ends).map(([end, samples]) => [`${load}.${end}`, {
          ms: summarize(samples.map((s) => s.ms)).medianMs,
          bytes: summarize(samples.map((s) => s.bytes)).medianMs,
        }])
      ),
    ),
  };
}

/** The middle time and byte count of each step of each app. */
export function appsRun(times: AppTimes): Run {
  return {
    data,
    values: Object.fromEntries(
      Object.entries(times).flatMap(([name, samples]) =>
        steps.map((step) => [`${name}.${step}`, {
          ms: summarize(samples[step].map((s) => s.ms)).medianMs,
          bytes: summarize(samples[step].map((s) => s.bytes)).medianMs,
        }])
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
  const prepared = new Map<
    string,
    { apps: Prepared; writers: PreparedWriters }
  >();
  return {
    name: "Apps",
    actions,
    measures: {
      ms: { name: "time", unit: "ms", limitPercent: limits.ms },
      bytes: {
        name: "socket bytes",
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
    versionMinutes: 25,
    async prepare(root) {
      const version = {
        assets: await build(root, temp),
        binary: join(target(root), "release/cf"),
        patterns: join(root, "patterns"),
      };
      const apps = await prepareApps(version, temp);
      const writers = await prepareWriters(apps, temp);
      prepared.set(root, { apps, writers });
    },
    programs: [
      async (root) =>
        appsRun(await timeApps(prepared.get(root)!.apps, iterations)),
      async (root) =>
        writersRun(await timeWriters(prepared.get(root)!.writers, iterations)),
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
