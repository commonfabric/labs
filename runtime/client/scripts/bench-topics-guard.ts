/**
 * Times the Topics page of this checkout against a baseline commit on the same
 * machine, and fails when an action takes longer, or moves more bytes over the
 * socket, than the limits allow.
 */

import { parseArgs } from "@std/cli/parse-args";
import { fromFileUrl, join, resolve } from "@std/path";
import { z } from "zod";

import { minOf } from "@commonfabric/collections/math";

import baseline from "../bench/topics-timing-baseline.json" with {
  type: "json",
};

const usage =
  `deno task bench-topics-guard [--baseline COMMIT] [--limit PERCENT]
  [--bytes-limit PERCENT] [--iterations 5] [--output FILE] [--report-only]

Compares this checkout with the commit in topics-timing-baseline.json. Each
version is built and run once untimed, then runs twice, in mirrored order. Its
lowest time and its lowest byte count are compared.
--limit is the slowdown, in percent, that fails the run. --bytes-limit is the
growth in socket bytes that does. With --report-only either one is printed and
the run passes.`;

/** The delay and rate at which opening a Topic takes as long as on Watershed. */
const rtt = 28, mbps = 15;

const size = 4800;

/** Times of writes vary too much between runs to hold them to a limit. */
const actions = {
  cold: "Open the board in a fresh browser",
  reload: "Reload the board",
  switchCold: "Open the largest Topic in the list",
  switchNext: "Open the next largest Topic",
  search: "Search",
};

type Action = keyof typeof actions;

const recordSchema = z.object({
  gitSha: z.string(),
  snapshot: z.object({ generated: z.string() }),
  browser: z.record(
    z.string(),
    z.object({
      medianMs: z.number().positive(),
      payloadBytes: z.number().positive(),
    }),
  ),
});

/** The parts of a benchmark record that the comparison reads. */
export type Run = z.infer<typeof recordSchema>;

/** A measured value in each version, and whether it grew past its limit. */
export interface Growth {
  before: number;
  after: number;
  percent: number;
  over: boolean;
}

/** One action's time and socket bytes, each from the version's lowest run. */
export interface Change {
  action: Action;
  ms: Growth;
  bytes: Growth;
}

/** The growth, in percent, that each measurement allows. */
export interface Limits {
  ms: number;
  bytes: number;
}

/** Throws when a variable makes both versions run the same prebuilt programs. */
export function checkEnvironment(names: string[]) {
  const shared = ["CF_RELEASE_DIR", "CF_TEST_BIN_DIR"]
    .filter((name) => names.includes(name));
  if (shared.length) {
    throw new Error(
      "Unset " + shared.join(" and ") +
        ", so that each version runs its own programs",
    );
  }
}

/** Compares the runs of two versions that timed the same generated board. */
export function compareRuns(
  before: Run[],
  after: Run[],
  limits: Limits,
): Change[] {
  const shapes = new Set(
    [...before, ...after].map((run) => run.snapshot.generated),
  );
  if (!before.length || !after.length) throw new Error("Missing runs");
  if (shapes.size !== 1) {
    throw new Error(
      "The versions generate different boards. Move the baseline to a commit " +
        "that generates the current one.",
    );
  }
  return (Object.keys(actions) as Action[]).map((action) => {
    const key = `${rtt}ms-${mbps}mbps.topics.scale.${size}.${action}`;
    // Other work on the machine only adds to a value, so the lowest is compared.
    const growth = (
      field: "medianMs" | "payloadBytes",
      limit: number,
    ): Growth => {
      const [from, to] = [before, after].map((runs) =>
        minOf(runs.map((run) => {
          const metric = run.browser[key];
          if (!metric) throw new Error("Missing timing " + key);
          return metric[field];
        }))
      );
      const percent = (to - from) / from * 100;
      return { before: from, after: to, percent, over: percent > limit };
    };
    return {
      action,
      ms: growth("medianMs", limits.ms),
      bytes: growth("payloadBytes", limits.bytes),
    };
  });
}

/** Formats the comparison as a Markdown table. */
export function table(changes: Change[]): string {
  const cells = ({ before, after, percent, over }: Growth, unit: string) =>
    `${before.toFixed(0)} ${unit} | ${after.toFixed(0)} ${unit} | ` +
    `${percent < 0 ? "" : "+"}${percent.toFixed(1)}%` +
    (over ? " (over the limit)" : "");
  return [
    "| Action | Baseline | This version | Change |",
    "| --- | ---: | ---: | ---: |",
    ...changes.flatMap(({ action, ms, bytes }) => [
      `| ${actions[action]} | ${cells(ms, "ms")} |`,
      `| ${actions[action]}, socket bytes | ${cells(bytes, "B")} |`,
    ]),
  ].join("\n");
}

async function run(cwd: string, command: string, args: string[]) {
  const { success } = await new Deno.Command(command, {
    args,
    cwd,
    stdout: "inherit",
    stderr: "inherit",
  }).output();
  if (!success) throw new Error(command + " " + args[0] + " failed");
}

/** Runs the benchmark that belongs to the checkout at `root`. */
async function measure(root: string, iterations: number, history: string) {
  await run(root, Deno.execPath(), [
    "task",
    "bench-row-demos",
    ...["--suite", "topics", "--only", "browser"],
    ...["--topics-sizes", String(size), "--rtt-ms", String(rtt)],
    ...["--mbps", String(mbps)],
    ...["--iterations", String(iterations), "--history", history],
  ]);
  const lines = (await Deno.readTextFile(history)).trim().split("\n");
  return recordSchema.parse(JSON.parse(lines[lines.length - 1]));
}

async function main() {
  const flags = parseArgs(Deno.args, {
    string: ["baseline", "limit", "bytes-limit", "iterations", "output"],
    boolean: ["report-only", "help"],
    unknown() {
      throw new Error(usage);
    },
  });
  if (flags.help) return console.log(usage);
  const commit = flags.baseline ?? baseline.commit;
  const limits = {
    ms: Number(flags.limit ?? baseline.limitPercent),
    bytes: Number(flags["bytes-limit"] ?? baseline.bytesLimitPercent),
  };
  const iterations = Number(flags.iterations ?? 5);
  if (
    !/^[0-9a-f]{40}$/.test(commit) || !(limits.ms > 0) || !(limits.bytes > 0) ||
    !Number.isSafeInteger(iterations) || iterations < 1 || flags.output === ""
  ) throw new Error(usage);
  checkEnvironment(Object.keys(Deno.env.toObject()));
  const root = resolve(fromFileUrl(import.meta.url), "../../../..");
  const temp = await Deno.makeTempDir({ prefix: "topics-guard-" });
  const old = join(temp, "baseline");
  try {
    await run(root, "git", ["worktree", "add", "--detach", old, commit]);
    // The first run after a build is slower, so one run of each is discarded.
    for (const [i, dir] of [root, old].entries()) {
      await measure(dir, 1, join(temp, "discarded-" + i + ".jsonl"));
    }
    const before: Run[] = [], after: Run[] = [];
    for (const [i, base] of [true, false, false, true].entries()) {
      (base ? before : after).push(
        await measure(
          base ? old : root,
          iterations,
          join(temp, "run-" + i + ".jsonl"),
        ),
      );
    }
    const changes = compareRuns(before, after, limits);
    const text =
      `Topics page against ${commit}, limits ${limits.ms}% for time and ` +
      `${limits.bytes}% for socket bytes\n\n` +
      table(changes);
    console.log("\n" + text);
    if (flags.output) {
      await Deno.writeTextFile(
        flags.output,
        JSON.stringify({ commit, limits, changes, before, after }) + "\n",
      );
    }
    const summary = Deno.env.get("GITHUB_STEP_SUMMARY");
    if (summary) {
      await Deno.writeTextFile(summary, text + "\n", { append: true });
    }
    if (
      changes.some((c) => c.ms.over || c.bytes.over) && !flags["report-only"]
    ) {
      Deno.exitCode = 1;
    }
  } finally {
    await run(root, "git", ["worktree", "remove", "--force", old])
      .catch((error) => console.error(error));
    await Deno.remove(temp, { recursive: true });
  }
}

if (import.meta.main) await main();
