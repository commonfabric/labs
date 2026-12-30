/**
 * Times the server's operations in this checkout against a baseline commit on
 * the same machine, and fails when one takes longer than the limit allows.
 */

import { parseArgs } from "@std/cli/parse-args";
import { join } from "@std/path";
import { z } from "zod";

import {
  labelCounts,
  timingName as labelTimingName,
} from "../../../tasks/add-label-check-benchmarks.ts";
import {
  chartedFigures,
  chartNames,
} from "../../../tasks/add-topics-engine-benchmarks.ts";
import baseline from "../bench/server-timing-baseline.json" with {
  type: "json",
};
import {
  type Benchmark,
  guard,
  optionNames,
  readOptions,
  type Run,
} from "./bench-guard.ts";
import { loadName, steadyLoad, type SteadyTimes } from "./bench-steady-load.ts";

const usage =
  `deno task bench-server-guard [--baseline COMMIT] [--limit PERCENT]
  [--output FILE] [--report-only] [--finding FILE] [--passed COMMIT]
  [--search-minutes 150]

Compares this checkout with the commit in server-timing-baseline.json. Each
version's programs are built once. Both versions run each program at the same
moment, four times, and the middle of the four ratios is compared.
--limit is the slowdown, in percent, that fails the run, for every operation.
Without it, the limits are those in server-timing-baseline.json. With
--report-only a slowdown is printed and the run passes.
Otherwise a failed comparison is repeated once. With --finding, the operations
that fail again are written to FILE, with the commits that can hold the cause.
The search builds and times versions between the baseline and this checkout,
first the one that --passed names, and starts none that would exceed
--search-minutes.`;

/** An operation of the `gate-a` program, and what a report calls it. */
interface Operation {
  name: string;
  operation: string;
  size: number;
}

/**
 * The workloads of the `gate-a` program that are run, and what is compared.
 * `current` takes less than a microsecond, and `handler` and `add_favorite`
 * differ by more than 10% between copies of one program, so none of them can be
 * held to a limit. `join` is among the Topics engine timings.
 */
const gateA: Record<string, Operation[]> = {
  server: [
    { name: "make 1000 label checks", operation: "cfc", size: 1000 },
    { name: "file 100 topics in one batch", operation: "batch", size: 100 },
    ...[100, 10000].map((size) => ({
      name: `compute the activity list from loaded rows, ${size} topics`,
      operation: "cold_view",
      size,
    })),
  ],
  fabrichat: Object.entries({
    cold_open: "open a chat",
    send: "send a chat message",
    show_earlier: "show earlier chat messages",
    open_thread: "open a chat thread",
    expand_quote: "expand a quoted chat message",
  }).map(([operation, name]) => ({
    name: `${name}, 10000 messages`,
    operation,
    size: 10000,
  })),
  home: [
    { name: "create a Home", operation: "create", size: 5 },
    ...Object.entries({
      cold_open: "open a Home",
      tab_switch: "switch tabs in a Home",
      toggle_summaries: "toggle summaries in a Home",
    }).map(([operation, name]) => ({
      name: `${name}, 100 pieces`,
      operation,
      size: 100,
    })),
  ],
  labels: labelCounts.map((size) => ({
    name: labelTimingName(size),
    operation: "commit",
    size,
  })),
};

/** The parts of a printed figure that say what was timed, and its time. */
const figureSchema = z.object({ median_ms: z.number().positive() });

/** The program's record of each operation, in the arrangement that ships. */
function gateAFigures(workload: string, output: string) {
  const records = output.trim().split("\n")
    .map((line) => JSON.parse(line) as Record<string, unknown>)
    .filter(({ arm }) => arm === "rows");
  return gateA[workload].map(({ name, operation, size }) => {
    const found = records.filter((record) =>
      record.operation === operation && record.size === size
    );
    if (found.length !== 1) {
      throw new Error(
        `Expected one figure for "${name}", found ${found.length}`,
      );
    }
    return { name, record: found[0] };
  });
}

function timesOf(
  figures: { name: string; record: Record<string, unknown> }[],
): Run {
  return {
    values: Object.fromEntries(
      figures.map(({ name, record }) => [
        name,
        { ms: figureSchema.parse(record).median_ms },
      ]),
    ),
  };
}

/** Reads the compared times from the output of the Topics engine measurement. */
export function topicsEngineRun(output: string): Run {
  return timesOf(chartedFigures(output));
}

/** Reads the compared times from the output of a workload of `gate-a`. */
export function gateARun(workload: string, output: string): Run {
  return timesOf(gateAFigures(workload, output));
}

/** What a report calls each time of the steady load. */
const steadyNames = {
  saved: `save an edit under a steady load, ${loadName}`,
  seen: `see another person's edit under a steady load, ${loadName}`,
};

/** The compared times of the steady load. */
export function steadyRun({ saved, seen }: SteadyTimes): Run {
  return {
    values: {
      [steadyNames.saved]: { ms: saved.p50 },
      [steadyNames.seen]: { ms: seen.p50 },
    },
  };
}

const actions = Object.fromEntries(
  [
    ...chartNames,
    ...Object.values(gateA).flat().map(({ name }) => name),
    ...Object.values(steadyNames),
  ].map((name) => [name, name]),
);

/** Runs a program in `cwd`, with `env` added, and returns what it prints. */
async function output(
  cwd: string,
  command: string,
  args: string[],
  env: Record<string, string> = {},
) {
  const { success, stdout } = await new Deno.Command(command, {
    args,
    cwd,
    env,
    stderr: "inherit",
  }).output();
  if (!success) throw new Error(command + " failed");
  return new TextDecoder().decode(stdout);
}

const artifactSchema = z.object({
  target: z.object({ name: z.string() }).optional(),
  executable: z.string().nullish(),
});

/** Finds the programs that Cargo's messages say it built. */
export function builtPrograms(messages: string) {
  const programs = new Map(
    messages.trim().split("\n").flatMap((line) => {
      const { target, executable } = artifactSchema.parse(JSON.parse(line));
      return target && executable ? [[target.name, executable] as const] : [];
    }),
  );
  const find = (name: string) => {
    const path = programs.get(name);
    if (!path) throw new Error("Cargo built no " + name);
    return path;
  };
  return { topicsEngine: find("topics-figures"), gateA: find("gate-a") };
}

/** The comparison of the server's operations. */
export function serverBenchmark(
  limitPercent: number,
  actionLimits?: Record<string, number>,
): Benchmark {
  const programs = new Map<string, ReturnType<typeof builtPrograms>>();
  const core = (root: string) => join(root, "runtime/core");
  const built = (root: string) => {
    const found = programs.get(root);
    if (!found) throw new Error("Build the programs of " + root + " first");
    return found;
  };
  return {
    name: "Server",
    actions,
    measures: {
      ms: { name: "time", unit: "ms", limitPercent, actionLimits },
    },
    order: { rounds: 4 },
    paths: ["runtime/core"],
    versionMinutes: 40,
    async prepare(root) {
      // Each version keeps its programs in its own checkout.
      const target = join(core(root), "target");
      const messages = await output(core(root), "cargo", [
        ...["build", "--release", "--locked", "--target-dir", target],
        ...["--package", "commonfabric-core-workloads"],
        ...["--test", "topics-figures", "--example", "gate-a"],
        ...["--bin", "load_test"],
        ...["--package", "commonfabric-core-server"],
        ...["--bin", "commonfabric-row-server"],
        "--message-format=json-render-diagnostics",
      ], { CARGO_BUILD_BUILD_DIR: target });
      programs.set(root, builtPrograms(messages));
    },
    programs: [
      async (root) =>
        topicsEngineRun(
          await output(core(root), built(root).topicsEngine, ["--measure"]),
        ),
      ...Object.keys(gateA).map((name) => async (root: string) =>
        gateARun(name, await output(core(root), built(root).gateA, [name]))
      ),
      async (root) =>
        steadyRun(await steadyLoad(join(core(root), "target/release"))),
    ],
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
  const options = readOptions(flags, baseline.commit);
  const limit = Number(flags.limit ?? baseline.limitPercent);
  if (!options || !(limit > 0 && limit < Infinity)) throw new Error(usage);
  const actionLimits = flags.limit === undefined
    ? baseline.actionLimitPercent
    : undefined;
  await guard(serverBenchmark(limit, actionLimits), options);
}

if (import.meta.main) await main();
