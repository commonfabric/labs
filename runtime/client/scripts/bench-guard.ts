/**
 * Compares a benchmark's timings in this checkout with those of a baseline
 * commit on the same machine. When an action is over its limit twice, it
 * searches for the commit that made it slower.
 */

import { cpus } from "@node/os";
import { fromFileUrl, join, resolve } from "@std/path";

import { type Cause, findCause, type Timer } from "./bench-cause.ts";

/** What one run of a benchmark measured. */
export interface Run {
  /** Names the generated data. Only runs on the same data are compared. */
  data?: string;

  /** The value of each measure, for each action. */
  values: Record<string, Record<string, number>>;
}

/** Something that is measured for each action, such as its time. */
export interface Measure {
  name: string;
  unit: string;

  /** The growth, in percent, that a version may have over the baseline. */
  limitPercent: number;

  /** The growth allowed for each action that has a limit of its own. */
  actionLimits?: Record<string, number>;
}

/** How the runs of two versions are ordered, and so how they are compared. */
export type Order = Turns | Together;

/** One version runs at a time. */
interface Turns {
  /**
   * Whether each run is of the baseline. Mirrored order spreads a slow change of
   * the machine over both versions.
   */
  baselineTurns: boolean[];

  /** Returns the value that stands for the runs of one version. */
  combine: (values: number[]) => number;
}

/**
 * Both versions run at the same moment, so that a change of the machine reaches
 * both. The middle of the rounds' ratios is compared.
 */
interface Together {
  rounds: number;
}

/** What a comparison needs to know about a benchmark. */
export interface Benchmark {
  /** The name that starts each report, such as `Topics page`. */
  name: string;

  /** The description of each action. Reports of a slowdown name it. */
  actions: Record<string, string>;

  measures: Record<string, Measure>;

  order: Order;

  /** The Git pathspecs of the files that can change the timings. */
  paths: string[];

  /** The minutes that building and timing one more version takes at most. */
  versionMinutes: number;

  /** Builds the checkout at `root` and does what its first run needs. */
  prepare: (root: string) => Promise<void>;

  /**
   * The programs of one run. Each runs the copy that belongs to the checkout at
   * `root` and returns the values of its own actions.
   */
  programs: ((root: string) => Promise<Run>)[];
}

/** A measured value in each version, and whether it grew past its limit. */
export interface Growth {
  before: number;
  after: number;
  percent: number;
  over: boolean;
}

/** One action's growth in each measure. */
export interface Change {
  action: string;
  measures: Record<string, Growth>;
}

/** The parts of a benchmark that decide how runs are compared. */
export type Rules = Pick<Benchmark, "actions" | "measures" | "order">;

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

/** The growth, in percent, that a measure allows for an action. */
function limitOf({ limitPercent, actionLimits }: Measure, action: string) {
  return actionLimits?.[action] ?? limitPercent;
}

/** Describes the limits of each measure. */
export function describeLimits(
  { actions, measures }: Pick<Rules, "actions" | "measures">,
): string[] {
  return Object.values(measures).map(
    ({ name, limitPercent, actionLimits = {} }) => {
      const own = Object.entries(actionLimits)
        .map(([action, limit]) => `${limit}% for "${actions[action]}"`);
      return `${limitPercent}% for ${name}` +
        (own.length ? ` (${own.join(", ")})` : "");
    },
  );
}

function valuesOf(runs: Run[], action: string, measure: string): number[] {
  return runs.map(({ values }) => {
    const value = values[action]?.[measure];
    if (value === undefined) {
      throw new Error(`Missing ${measure} of ${action}`);
    }
    return value;
  });
}

function median(values: number[]): number {
  const sorted = values.toSorted((a, b) => a - b);
  const middle = Math.floor(sorted.length / 2);
  return sorted.length % 2
    ? sorted[middle]
    : (sorted[middle - 1] + sorted[middle]) / 2;
}

/** The values that stand for two versions, given those of their runs. */
function combined(order: Order, before: number[], after: number[]) {
  if (!("rounds" in order)) {
    return { before: order.combine(before), after: order.combine(after) };
  }
  if (before.length !== after.length) throw new Error("Missing runs");
  const from = median(before);
  const ratio = median(after.map((value, i) => value / before[i]));
  return { before: from, after: from * ratio };
}

/** Compares the runs of two versions that used the same data. */
export function compareRuns(
  rules: Rules,
  before: Run[],
  after: Run[],
): Change[] {
  if (!before.length || !after.length) throw new Error("Missing runs");
  if (new Set([...before, ...after].map((run) => run.data)).size !== 1) {
    throw new Error(
      "The versions generate different data. Move the baseline to a commit " +
        "that generates the current data.",
    );
  }
  return Object.keys(rules.actions).map((action) => ({
    action,
    measures: Object.fromEntries(
      Object.entries(rules.measures).map(([key, measure]) => {
        const values = combined(
          rules.order,
          valuesOf(before, action, key),
          valuesOf(after, action, key),
        );
        const percent = (values.after - values.before) / values.before * 100;
        return [key, {
          ...values,
          percent,
          over: percent > limitOf(measure, action),
        }];
      }),
    ),
  }));
}

/** Writes a number with at most four significant digits, or as an integer. */
function amount(value: number) {
  return String(value >= 1000 ? Math.round(value) : +value.toPrecision(4));
}

/** Formats the comparison as a Markdown table. */
export function table(rules: Rules, changes: Change[]): string {
  const [first] = Object.keys(rules.measures);
  return [
    "| Action | Baseline | This version | Change |",
    "| --- | ---: | ---: | ---: |",
    ...changes.flatMap(({ action, measures }) =>
      Object.entries(measures).map(([key, growth]) => {
        const { name, unit } = rules.measures[key];
        const { before, after, percent, over } = growth;
        return `| ${rules.actions[action]}${key === first ? "" : ", " + name}` +
          ` | ${amount(before)} ${unit} | ${amount(after)} ${unit}` +
          ` | ${percent < 0 ? "" : "+"}${percent.toFixed(1)}%` +
          `${over ? " (over the limit)" : ""} |`;
      })
    ),
  ].join("\n");
}

/** Tells whether any measure of an action is over its limit. */
export function isOver({ measures }: Change): boolean {
  return Object.values(measures).some((growth) => growth.over);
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
  return all.map(({ action, measures }, i) => ({
    action,
    measures: Object.fromEntries(
      Object.entries(measures).map(([key, growth]) => [key, {
        ...growth,
        over: first[i].measures[key].over && repeat[i].measures[key].over,
      }]),
    ),
  })).filter(isOver);
}

/**
 * How much of the slowdown in `change` a version between the two compared ones
 * has, for each measure that is over its limit: 0 is as fast as the fast version,
 * and 1 is as slow as the slow one. `beside` holds the runs of the slow version
 * at the same moments, when the order has them.
 */
export function slownessOf(
  { order }: Pick<Rules, "order">,
  { action, measures }: Change,
  runs: Run[],
  beside: Run[],
): number[] {
  return Object.entries(measures).filter(([, { over }]) => over).map((
    [key, { before, after }],
  ) => {
    const values = valuesOf(runs, action, key);
    let value: number;
    if ("rounds" in order) {
      const pair = combined(order, values, valuesOf(beside, action, key));
      value = after * pair.before / pair.after;
    } else {
      value = order.combine(values);
    }
    return (value - before) / (after - before);
  });
}

/** Runs the programs of the version at `root` once, one after another. */
async function runPrograms(
  programs: Benchmark["programs"],
  root: string,
): Promise<Run> {
  const parts: Run[] = [];
  for (const program of programs) parts.push(await program(root));
  return merged(parts);
}

/** One run, from the values that each of its programs returned. */
function merged(parts: Run[]): Run {
  return {
    data: parts[0].data,
    values: Object.assign({}, ...parts.map(({ values }) => values)),
  };
}

/** Runs the versions in two checkouts in the benchmark's order. */
export async function runVersions(
  { order, programs }: Pick<Benchmark, "order" | "programs">,
  old: string,
  root: string,
): Promise<{ before: Run[]; after: Run[] }> {
  if (!("rounds" in order)) {
    const before: Run[] = [], after: Run[] = [];
    for (const turn of order.baselineTurns) {
      (turn ? before : after).push(
        await runPrograms(programs, turn ? old : root),
      );
    }
    return { before, after };
  }
  const rounds = Array.from({ length: order.rounds }, () => ({
    before: [] as Run[],
    after: [] as Run[],
  }));
  for (const program of programs) {
    for (const { before, after } of rounds) {
      // A failure is thrown once neither version uses its checkout any more.
      const both = await Promise.allSettled([program(old), program(root)]);
      const [first, second] = both.map((result) => {
        if (result.status === "rejected") throw result.reason;
        return result.value;
      });
      before.push(first);
      after.push(second);
    }
  }
  return {
    before: rounds.map(({ before }) => merged(before)),
    after: rounds.map(({ after }) => merged(after)),
  };
}

/** A commit as a report of a slowdown shows it. */
export interface Commit {
  sha: string;
  author: string;
  title: string;
}

/**
 * The slowdowns in the format that `tasks/benchmark-comment.ts` reads. `causes`
 * holds the result of each search that has finished.
 */
export function finding(
  { name, actions, measures }: Pick<Benchmark, "name" | "actions" | "measures">,
  versions: { accepted: string; tested: string; run: string },
  changes: Change[],
  commits: Commit[],
  causes: Map<string, Cause>,
) {
  const known = new Map(commits.map((commit) => [commit.sha, commit]));
  return {
    benchmark: name,
    ...versions,
    slowdowns: changes.map((change) => {
      const cause = causes.get(change.action);
      return {
        action: actions[change.action],
        measures: Object.entries(change.measures).map((
          [key, { before, after }],
        ) => ({
          name: measures[key].name,
          unit: measures[key].unit,
          limitPercent: limitOf(measures[key], change.action),
          before,
          after,
        })),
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

/** Names the model and the number of a machine's logical processors. */
export function describeProcessors(processors: { model: string }[]): string {
  const models = new Set(processors.map(({ model }) => model.trim()));
  const names = [...models].filter(Boolean).join(" and ");
  return (names || "unknown processor") +
    `, logical processors: ${processors.length}`;
}

async function git(root: string, ...args: string[]) {
  const { success, stdout } = await new Deno.Command("git", {
    args,
    cwd: root,
    stderr: "inherit",
  }).output();
  if (!success) throw new Error("git " + args[0] + " failed");
  return new TextDecoder().decode(stdout).trim();
}

/** The commits after `from` that change `paths`, oldest first. */
export async function commitsSince(
  root: string,
  from: string,
  paths: string[],
): Promise<Commit[]> {
  const log = await git(
    root,
    ...["log", "--first-parent", "--reverse", "--format=%H%x00%an%x00%s"],
    ...[from + "..HEAD", "--", ...paths],
  );
  return log.split("\n").filter(Boolean).map((line) => {
    const [sha, author, title] = line.split("\0");
    return { sha, author, title };
  });
}

/** The newest commit up to `commit` that changes `paths`. */
export function lastRelated(
  root: string,
  commit: string,
  paths: string[],
): Promise<string> {
  return git(
    root,
    ...["log", "-1", "--first-parent", "--format=%H", commit],
    ...["--", ...paths],
  );
}

/** Runs a program in `cwd`, with its output shown, and throws if it fails. */
export async function run(cwd: string, command: string, args: string[]) {
  const { success } = await new Deno.Command(command, {
    args,
    cwd,
    stdout: "inherit",
    stderr: "inherit",
  }).output();
  if (!success) throw new Error(command + " " + args[0] + " failed");
}

/** The names of the options that `readOptions()` reads. */
export const optionNames = [
  "baseline",
  "output",
  "finding",
  "passed",
  "search-minutes",
] as const;

/** How to run a comparison. */
export interface Options {
  /** The commit to compare with. */
  baseline: string;

  /** Where to write the comparison as JSON. */
  output?: string;

  /** Where to write the slowdowns, which are then searched for their cause. */
  finding?: string;

  /** The version of the last run that passed. */
  passed?: string;

  /** The minutes that the search may take, without confirming its result. */
  searchMinutes: number;

  /** Whether a slowdown is only reported. */
  reportOnly: boolean;
}

/** Returns the options in parsed flags, or `undefined` if one is invalid. */
export function readOptions(
  flags:
    & { [name in typeof optionNames[number]]?: string }
    & { "report-only": boolean },
  accepted: string,
): Options | undefined {
  const { baseline = accepted, output, finding, passed } = flags;
  const searchMinutes = Number(flags["search-minutes"] ?? 190);
  const commit = /^[0-9a-f]{40}$/;
  if (
    !commit.test(baseline) || output === "" || finding === "" ||
    !(searchMinutes >= 0 && searchMinutes < Infinity) ||
    (passed && !commit.test(passed))
  ) return;
  return {
    baseline,
    output,
    finding,
    passed: passed || undefined,
    searchMinutes,
    reportOnly: flags["report-only"],
  };
}

/**
 * The minutes after the start of a search at which the timings that search, and
 * those that confirm the result, must have ended. The two versions that confirm a
 * commit have time of their own, so a search that uses all of its time can still
 * be confirmed.
 */
export function timeLimits(
  { versionMinutes }: Pick<Benchmark, "versionMinutes">,
  searchMinutes: number,
): { search: number; check: number } {
  return { search: searchMinutes, check: searchMinutes + 2 * versionMinutes };
}

/** Prints the text, and adds it to the summary of a CI run. */
export async function report(text: string) {
  console.log("\n" + text);
  const summary = Deno.env.get("GITHUB_STEP_SUMMARY");
  if (summary) {
    await Deno.writeTextFile(summary, text + "\n\n", { append: true });
  }
}

/** Compares this checkout with the baseline, and sets a failing exit code. */
export async function guard(benchmark: Benchmark, options: Options) {
  checkEnvironment(Object.keys(Deno.env.toObject()));
  const { order, programs, paths } = benchmark;
  const { baseline } = options;
  const root = resolve(fromFileUrl(import.meta.url), "../../../..");
  const temp = await Deno.makeTempDir({ prefix: "bench-guard-" });
  const old = join(temp, "baseline");
  try {
    await run(root, "git", ["worktree", "add", "--detach", old, baseline]);
    for (const dir of [root, old]) await benchmark.prepare(dir);
    const { before, after } = await runVersions(benchmark, old, root);
    const changes = compareRuns(benchmark, before, after);
    const limits = describeLimits(benchmark);
    const machine = describeProcessors(cpus());
    await report(
      `${benchmark.name} against ${baseline}, limits ${
        limits.join(" and ")
      }\n\nMachine: ${machine}\n\n` + table(benchmark, changes),
    );
    if (options.output) {
      await Deno.writeTextFile(
        options.output,
        JSON.stringify({
          baseline,
          machine,
          limits,
          changes,
          before,
          after,
        }) + "\n",
      );
    }
    if (options.reportOnly || !changes.some(isOver)) return;

    const repeat = await runVersions(benchmark, old, root);
    const again = compareRuns(benchmark, repeat.before, repeat.after);
    const slow = confirmed(
      changes,
      again,
      compareRuns(
        benchmark,
        [...before, ...repeat.before],
        [...after, ...repeat.after],
      ),
    );
    await report(
      "The comparison was repeated because it failed. " +
        (slow.length ? "It failed again." : "It passed.") + "\n\n" +
        table(benchmark, again),
    );
    if (!slow.length) return;
    Deno.exitCode = 1;
    if (!options.finding) return;

    const commits = await commitsSince(root, baseline, paths);
    const versions = {
      accepted: baseline,
      tested: await git(root, "rev-parse", "HEAD"),
      run: Deno.env.get("GITHUB_SERVER_URL") + "/" +
        Deno.env.get("GITHUB_REPOSITORY") + "/actions/runs/" +
        Deno.env.get("GITHUB_RUN_ID"),
    };
    const causes = new Map<string, Cause>();
    const file = options.finding;
    const write = () =>
      Deno.writeTextFile(
        file,
        JSON.stringify(finding(benchmark, versions, slow, commits, causes)),
      );
    // The slowdowns are reported even when the search is cut off.
    await write();
    if (!commits.length) return;

    const started = Date.now();
    const minutes = timeLimits(benchmark, options.searchMinutes);
    let longest = benchmark.versionMinutes * 60_000;
    type Timed = Map<string, Promise<{ runs: Run[]; beside: Run[] }>>;
    // The actions share timings. Those that confirm a cause are taken anew.
    const searched: Timed = new Map(), checked: Timed = new Map();
    const time = async (sha: string) => {
      const begun = Date.now();
      await run(old, "git", ["checkout", "--force", "--detach", sha]);
      await benchmark.prepare(old);
      let runs: Run[] = [], beside: Run[] = [];
      if ("rounds" in order) {
        const both = await runVersions(benchmark, old, root);
        [runs, beside] = [both.before, both.after];
      } else {
        for (const _ of before) runs.push(await runPrograms(programs, old));
      }
      longest = Math.max(longest, Date.now() - begun);
      if (runs[0].data !== before[0].data) {
        throw new Error("Version " + sha + " generates different data");
      }
      return { runs, beside };
    };
    const timer = (timed: Timed, change: Change, limit: number): Timer => ({
      slowness: async (sha) => {
        if (!timed.has(sha)) timed.set(sha, time(sha));
        const { runs, beside } = await timed.get(sha)!;
        return slownessOf(benchmark, change, runs, beside);
      },
      hasTime: (sha) =>
        timed.has(sha) ||
        Date.now() - started + longest <= limit * 60_000,
    });
    const passed = options.passed &&
      await lastRelated(root, options.passed, paths);
    for (const change of slow) {
      causes.set(
        change.action,
        await findCause(
          {
            accepted: baseline,
            commits: commits.map(({ sha }) => sha),
            ...(passed && { passed }),
          },
          timer(searched, change, minutes.search),
          timer(checked, change, minutes.check),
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
