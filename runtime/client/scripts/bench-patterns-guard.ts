/**
 * Times compiling, checking and installing patterns with the programs of this
 * checkout against those of an accepted version on the same machine, and fails
 * when a step takes longer than the limit allows.
 */

import { parseArgs } from "@std/cli/parse-args";
import { fromFileUrl, join, resolve } from "@std/path";
import { z } from "zod";

import { timingName } from "../../../tasks/add-pattern-benchmarks.ts";
import accepted from "../bench/pattern-timing-baseline.json" with {
  type: "json",
};
import {
  type Benchmark,
  commitsSince,
  guard,
  optionNames,
  readOptions,
  report,
  type Run,
  run,
} from "./bench-guard.ts";
import {
  PatternError,
  patterns,
  type Programs,
  steps,
  timePatterns,
} from "./bench-patterns.ts";

const usage =
  `deno task bench-patterns-guard [--baseline COMMIT] [--limit PERCENT]
  [--output FILE] [--report-only] [--finding FILE] [--passed COMMIT]
  [--search-minutes 190]

Compares this checkout with the commit in pattern-timing-baseline.json. Both
versions compile, check and install the patterns of that commit, at the same
moment, four times, and the middle of the four ratios is compared.
When this checkout refuses those patterns, the comparison uses the oldest later
commit whose patterns it accepts, and the report says so. When there is none,
nothing is compared and the run fails, also with --report-only.
--limit is the slowdown, in percent, that fails the run. With --report-only a
slowdown is printed and the run passes.
Otherwise a failed comparison is repeated once. With --finding, the steps that
fail again are written to FILE, with the commits that can hold the cause. The
search builds and times versions between the baseline and this checkout, first
the one that --passed names, and starts none that would exceed
--search-minutes. A single commit that is left is timed once more, with the
version before it. These two have time of their own.`;

/** The steps that are compared for each pattern, and what a report calls them. */
const patternSteps = Object.entries(patterns).flatMap(([size, { entry }]) =>
  steps.map((step) => ({ size, step, name: timingName(step, size, entry) }))
);

const medianSchema = z.object({ medianMs: z.number().positive() });

const recordSchema = z.object({
  patterns: z.record(
    z.string(),
    z.object({
      compile: medianSchema,
      check: medianSchema,
      install: medianSchema,
    }),
  ),
});

/** Reads the compared times from the record that `bench-patterns` writes. */
export function patternsRun(record: string): Run {
  const { patterns } = recordSchema.parse(JSON.parse(record));
  return {
    values: Object.fromEntries(
      patternSteps.map(({ size, step, name }) => [
        name,
        { ms: patterns[size][step].medianMs },
      ]),
    ),
  };
}

const target = (root: string) => join(root, "runtime/core/target");

/** Builds the programs that are timed, in the checkout at `root`. */
async function build(root: string) {
  const { success } = await new Deno.Command("cargo", {
    args: [
      ...["build", "--release", "--locked", "--target-dir", target(root)],
      ...["--bin", "cf", "--bin", "commonfabric-row-server"],
      ...["--bin", "commonfabric-compiler"],
    ],
    cwd: join(root, "runtime/core"),
    // Each version keeps its programs in its own checkout.
    env: { CARGO_BUILD_BUILD_DIR: target(root) },
    stdout: "inherit",
    stderr: "inherit",
  }).output();
  if (!success) throw new Error("cargo build failed");
}

/** Copies the patterns of `commit` to a directory of their own under `dir`. */
async function copyPatterns(root: string, commit: string, dir: string) {
  const copy = join(dir, commit);
  await Deno.mkdir(copy);
  const archive = join(copy, "patterns.tar");
  await run(root, "git", ["archive", "--output", archive, commit, "patterns"]);
  await run(copy, "tar", ["-xf", archive]);
  return join(copy, "patterns");
}

/** Which version's patterns are used. */
export interface Choice {
  /** The oldest version whose patterns are accepted, if there is one. */
  commit?: string;

  /** Why the first version's patterns are refused, when they are. */
  refusal?: string;
}

/**
 * Finds the first of `commits` whose patterns are accepted. `refusalOf` returns
 * why a version's patterns are refused, or `undefined` when they are accepted.
 */
export async function chooseVersion(
  commits: string[],
  refusalOf: (commit: string) => Promise<string | undefined>,
): Promise<Choice> {
  let refusal: string | undefined;
  for (const commit of commits) {
    const reason = await refusalOf(commit);
    if (reason === undefined) return { commit, refusal };
    refusal ??= reason;
  }
  return { refusal };
}

/** Says which version replaces the accepted one, or that none does. */
export function describeChoice(first: string, { commit, refusal }: Choice) {
  if (refusal === undefined) return;
  const reason = `This version cannot use the patterns of ${first}, the ` +
    "accepted version:\n\n```text\n" + refusal + "\n```\n\n";
  return commit
    ? "**The accepted version was replaced for this run.** " + reason +
      `The comparison uses ${commit} instead, the oldest later version whose ` +
      "patterns it can use. A slowdown from before that version does not " +
      "show. Move the accepted version in " +
      "`runtime/client/bench/pattern-timing-baseline.json` to it."
    : "**Compiling, checking and installing patterns were not compared.** " +
      reason + "It cannot use the patterns of any later version either.";
}

/**
 * Compiles, checks and installs the patterns under `source` with the programs of
 * the checkout at `root`. The script is the one beside this file for every
 * version, so that all are timed in the same way.
 */
async function timeVersion(root: string, source: string): Promise<Run> {
  const record = await Deno.makeTempFile({ prefix: "bench-patterns-" });
  try {
    const { success } = await new Deno.Command(Deno.execPath(), {
      args: [
        ...["run", "-A", "--frozen"],
        fromFileUrl(new URL("bench-patterns.ts", import.meta.url)),
        ...["--source", source, "--output", record],
      ],
      env: { CF_RELEASE_DIR: join(target(root), "release") },
      stdout: "null",
      stderr: "inherit",
    }).output();
    if (!success) throw new Error("bench-patterns failed");
    return patternsRun(await Deno.readTextFile(record));
  } finally {
    await Deno.remove(record);
  }
}

/** The comparison of the steps, with the patterns under `source`. */
export function patternsBenchmark(
  limitPercent: number,
  source: string,
): Benchmark {
  return {
    name: "Patterns",
    actions: Object.fromEntries(patternSteps.map(({ name }) => [name, name])),
    measures: { ms: { name: "time", unit: "ms", limitPercent } },
    order: { rounds: 4 },
    paths: ["runtime/core"],
    versionMinutes: 20,
    prepare: build,
    programs: [(root) => timeVersion(root, source)],
  };
}

async function main() {
  const flags = parseArgs(Deno.args, {
    string: [...optionNames, "limit"],
    boolean: ["report-only", "help"],
    unknown() {
      throw new Error(usage);
    },
  });
  if (flags.help) return console.log(usage);
  const options = readOptions(flags, accepted.commit);
  const limit = Number(flags.limit ?? accepted.limitPercent);
  if (!options || !(limit > 0 && limit < Infinity)) throw new Error(usage);

  const root = resolve(fromFileUrl(import.meta.url), "../../../..");
  const release = join(target(root), "release");
  const programs: Programs = {
    cf: join(release, "cf"),
    "commonfabric-compiler": join(release, "commonfabric-compiler"),
  };
  await build(root);
  const temp = await Deno.makeTempDir({ prefix: "bench-patterns-guard-" });
  try {
    const later = await commitsSince(root, options.baseline, ["patterns"]);
    const choice = await chooseVersion(
      [options.baseline, ...later.map(({ sha }) => sha)],
      async (commit) => {
        const source = await copyPatterns(root, commit, temp);
        try {
          await timePatterns(programs, source, 1);
        } catch (error) {
          if (!(error instanceof PatternError)) throw error;
          return error.message.replaceAll(source + "/", "").trim();
        }
      },
    );
    const note = describeChoice(options.baseline, choice);
    if (note) await report(note);
    if (!choice.commit) {
      Deno.exitCode = 1;
      return;
    }
    await guard(
      patternsBenchmark(limit, join(temp, choice.commit, "patterns")),
      { ...options, baseline: choice.commit },
    );
  } finally {
    await Deno.remove(temp, { recursive: true });
  }
}

if (import.meta.main) await main();
