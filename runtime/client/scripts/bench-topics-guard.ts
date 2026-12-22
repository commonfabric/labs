/**
 * Times the Topics page of this checkout against a baseline commit on the same
 * machine, and fails when an action takes longer than the limit allows.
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
  [--iterations 5] [--output FILE] [--report-only]

Compares this checkout with the commit in topics-timing-baseline.json. Each
version is built and run once untimed, then runs twice, in mirrored order, and
its faster run counts.
--limit is the slowdown, in percent, that fails the run. With --report-only a
slowdown is printed and the run passes.`;

/** The delay and rate at which opening a Topic takes as long as on Watershed. */
const rtt = 28, mbps = 15;

const size = 4800;

/** Times of writes vary too much between runs to hold them to a limit. */
const actions = {
  cold: "Open the board in a fresh browser",
  switchCold: "Open the largest Topic in the list",
  switchNext: "Open the next largest Topic",
  search: "Search",
};

type Action = keyof typeof actions;

const recordSchema = z.object({
  gitSha: z.string(),
  snapshot: z.object({ generated: z.string() }),
  browser: z.record(z.string(), z.object({ medianMs: z.number().positive() })),
});

/** The parts of a benchmark record that the comparison reads. */
export type Run = z.infer<typeof recordSchema>;

/** One action's fastest run, by median, for each version. */
export interface Change {
  action: Action;
  before: number;
  after: number;
  percent: number;
  slower: boolean;
}

/** Compares the runs of two versions that timed the same generated board. */
export function compareRuns(
  before: Run[],
  after: Run[],
  limit: number,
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
  // Other work on the machine slows a run, so the fastest one is compared.
  const fastest = (runs: Run[], action: Action) => {
    const key = `${rtt}ms-${mbps}mbps.topics.scale.${size}.${action}`;
    return minOf(runs.map((run) => {
      const timing = run.browser[key];
      if (!timing) throw new Error("Missing timing " + key);
      return timing.medianMs;
    }));
  };
  return (Object.keys(actions) as Action[]).map((action) => {
    const from = fastest(before, action), to = fastest(after, action);
    const percent = (to / from - 1) * 100;
    return {
      action,
      before: from,
      after: to,
      percent,
      slower: percent > limit,
    };
  });
}

/** Formats the comparison as a Markdown table. */
export function table(changes: Change[]): string {
  return [
    "| Action | Baseline | This version | Change |",
    "| --- | ---: | ---: | ---: |",
    ...changes.map((c) =>
      `| ${actions[c.action]} | ${c.before.toFixed(0)} ms | ` +
      `${c.after.toFixed(0)} ms | ${c.percent < 0 ? "" : "+"}` +
      `${c.percent.toFixed(1)}%${c.slower ? " (over the limit)" : ""} |`
    ),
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
    string: ["baseline", "limit", "iterations", "output"],
    boolean: ["report-only", "help"],
    unknown() {
      throw new Error(usage);
    },
  });
  if (flags.help) return console.log(usage);
  const commit = flags.baseline ?? baseline.commit;
  const limit = Number(flags.limit ?? baseline.limitPercent);
  const iterations = Number(flags.iterations ?? 5);
  if (
    !/^[0-9a-f]{40}$/.test(commit) || !(limit > 0) ||
    !Number.isSafeInteger(iterations) || iterations < 1 || flags.output === ""
  ) throw new Error(usage);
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
    const changes = compareRuns(before, after, limit);
    const text = `Topics page timing against ${commit}, limit ${limit}%\n\n` +
      table(changes);
    console.log("\n" + text);
    if (flags.output) {
      await Deno.writeTextFile(
        flags.output,
        JSON.stringify({ commit, limit, changes, before, after }) + "\n",
      );
    }
    const summary = Deno.env.get("GITHUB_STEP_SUMMARY");
    if (summary) {
      await Deno.writeTextFile(summary, text + "\n", { append: true });
    }
    if (changes.some((c) => c.slower) && !flags["report-only"]) {
      Deno.exitCode = 1;
    }
  } finally {
    await run(root, "git", ["worktree", "remove", "--force", old])
      .catch((error) => console.error(error));
    await Deno.remove(temp, { recursive: true });
  }
}

if (import.meta.main) await main();
