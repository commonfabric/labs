/**
 * Times the Topics page of this checkout against a baseline commit on the same
 * machine, and fails when an action takes longer, or moves more bytes over the
 * socket, than the limits allow.
 */

import { parseArgs } from "@std/cli/parse-args";
import { fromFileUrl, join, resolve } from "@std/path";
import { z } from "zod";

import { minOf } from "@commonfabric/collections/math";

import { type Cause, findCause } from "./bench-cause.ts";
import baseline from "../bench/topics-timing-baseline.json" with {
  type: "json",
};

const usage =
  `deno task bench-topics-guard [--baseline COMMIT] [--limit PERCENT]
  [--bytes-limit PERCENT] [--iterations 5] [--output FILE] [--report-only]
  [--finding FILE] [--passed COMMIT] [--search-minutes 150]

Compares this checkout with the commit in topics-timing-baseline.json. Each
version is built and run once untimed, then runs twice, in mirrored order. Its
lowest time and its lowest byte count are compared.
--limit is the slowdown, in percent, that fails the run. --bytes-limit is the
growth in socket bytes that does. With --report-only either one is printed and
the run passes.
Otherwise a failed comparison is repeated once. With --finding, the actions that
fail again are written to FILE, with the commits that can hold the cause. The
search builds and times versions between the baseline and this checkout, first
the one that --passed names, and starts none that would exceed --search-minutes.`;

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

function metricKey(action: Action) {
  return `${rtt}ms-${mbps}mbps.topics.scale.${size}.${action}`;
}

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

type Field = "medianMs" | "payloadBytes";

/**
 * The lowest value of an action in a version's runs. Other work on the machine
 * only adds to a value.
 */
function lowest(runs: Run[], action: Action, field: Field): number {
  const key = metricKey(action);
  return minOf(runs.map((run) => {
    const metric = run.browser[key];
    if (!metric) throw new Error("Missing timing " + key);
    return metric[field];
  }));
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
    const growth = (field: Field, limit: number): Growth => {
      const from = lowest(before, action, field);
      const to = lowest(after, action, field);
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

/**
 * The actions with a value over its limit in the comparison and in its repeat.
 * Their values are those of `all`, which compares the runs of both.
 */
export function confirmed(
  first: Change[],
  repeat: Change[],
  all: Change[],
): Change[] {
  return all.map((change, i) => {
    const growth = (field: "ms" | "bytes"): Growth => ({
      ...change[field],
      over: first[i][field].over && repeat[i][field].over,
    });
    return { ...change, ms: growth("ms"), bytes: growth("bytes") };
  }).filter(isOver);
}

function isOver({ ms, bytes }: Change) {
  return ms.over || bytes.over;
}

/**
 * Tells whether a version between the two that `change` compares has the
 * slowdown. It has it when the lowest value of its runs, for a measure that is
 * over its limit, is nearer to the slow version's than to the fast one's.
 */
export function hasSlowdown(change: Change, runs: Run[]): boolean {
  const nearer = (growth: Growth, field: Field) =>
    growth.over &&
    lowest(runs, change.action, field) > (growth.before + growth.after) / 2;
  return nearer(change.ms, "medianMs") || nearer(change.bytes, "payloadBytes");
}

/** A commit as a Topic shows it. */
export interface Commit {
  sha: string;
  author: string;
  title: string;
}

/**
 * The slowdowns in the format that `tasks/benchmark-topic.ts` reads. `causes`
 * holds the result of each search that has finished.
 */
export function finding(
  versions: { accepted: string; tested: string; run: string },
  changes: Change[],
  limits: Limits,
  commits: Commit[],
  causes: Map<Action, Cause>,
) {
  const known = new Map(commits.map((commit) => [commit.sha, commit]));
  return {
    benchmark: "Topics page",
    ...versions,
    slowdowns: changes.map(({ action, ms, bytes }) => {
      const cause = causes.get(action);
      return {
        action: actions[action],
        measures: [
          {
            name: "time",
            unit: "ms",
            before: ms.before,
            after: ms.after,
            limitPercent: limits.ms,
          },
          {
            name: "socket bytes",
            unit: "B",
            before: bytes.before,
            after: bytes.after,
            limitPercent: limits.bytes,
          },
        ],
        ...(cause && {
          cause: {
            ...cause,
            commits: cause.commits.map((sha) => known.get(sha)!),
          },
        }),
      };
    }),
  };
}

/** The parts of the repository that cannot change the page's speed. */
const unrelated = ["docs", "dashboard", "skills", ".github", "*.md"]
  .map((path) => ":!" + path);

async function git(root: string, ...args: string[]) {
  const { success, stdout } = await new Deno.Command("git", {
    args,
    cwd: root,
    stderr: "inherit",
  }).output();
  if (!success) throw new Error("git " + args[0] + " failed");
  return new TextDecoder().decode(stdout).trim();
}

/** The commits after `from` that can change the page's speed, oldest first. */
export async function commitsSince(
  root: string,
  from: string,
): Promise<Commit[]> {
  const log = await git(
    root,
    ...["log", "--first-parent", "--reverse", "--format=%H%x00%an%x00%s"],
    ...[from + "..HEAD", "--", ".", ...unrelated],
  );
  return log.split("\n").filter(Boolean).map((line) => {
    const [sha, author, title] = line.split("\0");
    return { sha, author, title };
  });
}

/** The newest commit up to `commit` that can change the page's speed. */
export function lastRelated(root: string, commit: string): Promise<string> {
  return git(
    root,
    ...["log", "-1", "--first-parent", "--format=%H", commit],
    ...["--", ".", ...unrelated],
  );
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

/**
 * Runs the benchmark that belongs to the checkout at `root`. It runs once more
 * when it fails, because its check of the network can fail by chance.
 */
async function measure(root: string, iterations: number, history: string) {
  const benchmark = () =>
    run(root, Deno.execPath(), [
      "task",
      "bench-row-demos",
      ...["--suite", "topics", "--only", "browser"],
      ...["--topics-sizes", String(size), "--rtt-ms", String(rtt)],
      ...["--mbps", String(mbps)],
      ...["--iterations", String(iterations), "--history", history],
    ]);
  await benchmark().catch((error) => {
    console.error(error);
    return benchmark();
  });
  const lines = (await Deno.readTextFile(history)).trim().split("\n");
  return recordSchema.parse(JSON.parse(lines[lines.length - 1]));
}

async function main() {
  const flags = parseArgs(Deno.args, {
    string: [
      ...["baseline", "limit", "bytes-limit", "iterations", "output"],
      ...["finding", "passed", "search-minutes"],
    ],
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
  const minutes = Number(flags["search-minutes"] ?? 150);
  if (
    !/^[0-9a-f]{40}$/.test(commit) || !(limits.ms > 0) || !(limits.bytes > 0) ||
    !Number.isSafeInteger(iterations) || iterations < 1 ||
    flags.output === "" ||
    flags.finding === "" || !(minutes >= 0 && minutes < Infinity) ||
    (flags.passed && !/^[0-9a-f]{40}$/.test(flags.passed))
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
    // Mirrored order spreads a slow change of the machine over both versions.
    const compare = async (name: string) => {
      const before: Run[] = [], after: Run[] = [];
      for (const [i, base] of [true, false, false, true].entries()) {
        (base ? before : after).push(
          await measure(
            base ? old : root,
            iterations,
            join(temp, name + "-" + i + ".jsonl"),
          ),
        );
      }
      return { before, after };
    };
    const { before, after } = await compare("run");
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
    if (flags["report-only"] || !changes.some(isOver)) return;

    const repeat = await compare("repeat");
    const again = compareRuns(repeat.before, repeat.after, limits);
    const slow = confirmed(
      changes,
      again,
      compareRuns(
        [...before, ...repeat.before],
        [...after, ...repeat.after],
        limits,
      ),
    );
    const repeated = "\nThe comparison was repeated because it failed. " +
      (slow.length ? "It failed again." : "It passed.") + "\n\n" +
      table(again) + "\n";
    console.log(repeated);
    if (summary) await Deno.writeTextFile(summary, repeated, { append: true });
    if (!slow.length) return;
    Deno.exitCode = 1;
    if (!flags.finding) return;

    const commits = await commitsSince(root, commit);
    const versions = {
      accepted: commit,
      tested: await git(root, "rev-parse", "HEAD"),
      run: Deno.env.get("GITHUB_SERVER_URL") + "/" +
        Deno.env.get("GITHUB_REPOSITORY") + "/actions/runs/" +
        Deno.env.get("GITHUB_RUN_ID"),
    };
    const causes = new Map<Action, Cause>();
    const file = flags.finding;
    const write = () =>
      Deno.writeTextFile(
        file,
        JSON.stringify(finding(versions, slow, limits, commits, causes)),
      );
    // The slowdowns are reported even when the search is cut off.
    await write();
    if (!commits.length) return;

    const started = Date.now();
    let longest = 25 * 60_000;
    const timed = new Map<string, Promise<Run[]>>();
    const time = async (sha: string) => {
      const begun = Date.now();
      await run(old, "git", ["checkout", "--force", "--detach", sha]);
      await measure(old, 1, join(temp, sha + "-discarded.jsonl"));
      const runs = [];
      for (const i of [1, 2]) {
        const history = join(temp, sha + "-" + i + ".jsonl");
        runs.push(await measure(old, iterations, history));
      }
      longest = Math.max(longest, Date.now() - begun);
      if (runs[0].snapshot.generated !== before[0].snapshot.generated) {
        throw new Error("Version " + sha + " generates a different board");
      }
      return runs;
    };
    const passed = flags.passed && await lastRelated(root, flags.passed);
    for (const change of slow) {
      causes.set(
        change.action,
        await findCause(
          {
            accepted: commit,
            commits: commits.map(({ sha }) => sha),
            ...(passed && { passed }),
          },
          async (sha) => {
            if (!timed.has(sha)) timed.set(sha, time(sha));
            return hasSlowdown(change, await timed.get(sha)!);
          },
          (sha) =>
            timed.has(sha) ||
            Date.now() - started + longest <= minutes * 60_000,
        ),
      );
      await write();
    }
  } finally {
    await run(root, "git", ["worktree", "remove", "--force", old])
      .catch((error) => console.error(error));
    await Deno.remove(temp, { recursive: true });
  }
}

if (import.meta.main) await main();
