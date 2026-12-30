/**
 * Times a server under a fixed, steady load: people in many spaces edit shared
 * notes at even intervals. It runs the `load_test` program of the Rust
 * workloads against a new local server.
 */

import { parseArgs } from "@std/cli/parse-args";
import { fromFileUrl, join, resolve } from "@std/path";
import { z } from "zod";

import { withServer } from "../integration/browser.ts";
import { output } from "./bench-patterns.ts";

const usage = `deno task bench-steady-load [--output FILE]

Starts a server with shared notes, sends it edits at a fixed rate
and prints the times as JSON. Build the release programs first:
  cd runtime/core && cargo build --release --locked \\
    --bin load_test --bin commonfabric-row-server
CF_RELEASE_DIR names the directory that holds them, when it is not
runtime/core/target/release.
--output also writes the JSON to a file.`;

/** The load. Every space has the same number of people, who all see its note. */
export const load = {
  people: 200,
  spaces: 20,
  editsPerSecond: 60,
  seconds: 20,
};

/** Describes the load. It is part of each timing's name. */
export const loadName =
  `${load.editsPerSecond} edits a second in ${load.spaces} notes, ` +
  `${load.people / load.spaces} people each`;

const distributionSchema = z.object({
  n: z.number(),
  p50: z.number().positive(),
  // The programs of an older baseline print fewer numbers.
}).loose();

const recordSchema = z.object({
  setup_errors: z.number(),
  traffic: z.object({
    commit_ms: distributionSchema,
    peer_ms: distributionSchema,
    expected_peers: z.number(),
    unmatched: z.number(),
    refusals: z.number(),
    pending: z.number(),
    errors: z.number(),
    first_error: z.string().nullable(),
  }),
});

export type Distribution = z.infer<typeof distributionSchema>;

/** What the load measured, in milliseconds. */
export interface SteadyTimes {
  /** From an edit until its editor has the receipt. */
  saved: Distribution;

  /** From an edit until another person in the space has received it. */
  seen: Distribution;
}

/**
 * Reads the times from the output of `load_test run`. Throws unless every edit
 * was saved and reached everybody, because a lost edit has no time.
 */
export function steadyTimes(output: string): SteadyTimes {
  const { setup_errors, traffic } = recordSchema.parse(JSON.parse(output));
  const { commit_ms: saved, peer_ms: seen } = traffic;
  const edits = load.editsPerSecond * load.seconds;
  const failed = setup_errors + traffic.errors + traffic.refusals +
    traffic.pending + traffic.unmatched;
  if (
    failed || saved.n !== edits || seen.n !== traffic.expected_peers
  ) {
    throw new Error(
      `The server did not keep up with the steady load: ${saved.n} of ` +
        `${edits} edits saved, ${seen.n} of ${traffic.expected_peers} ` +
        `deliveries, first error ${traffic.first_error}`,
    );
  }
  return { saved, seen };
}

/** Runs the load with the release programs in `release`. */
export async function steadyLoad(release: string): Promise<SteadyTimes> {
  const temp = await Deno.makeTempDir({ prefix: "bench-steady-load-" });
  const program = join(release, "load_test");
  const root = join(temp, "server");
  const { people, spaces, editsPerSecond, seconds } = load;
  try {
    await output(program, [
      "seed",
      root,
      "note",
      String(people),
      String(spaces),
    ]);
    let printed = "";
    await withServer(
      join(release, "commonfabric-row-server"),
      [join(root, "server.json")],
      async (local) => {
        printed = await output(program, [
          ...["run", join(root, "fixture.json"), `ws://${local}/ws`],
          ...[String(editsPerSecond * seconds), String(seconds)],
          // How many people sign in at the same time.
          "32",
        ]);
      },
    );
    return steadyTimes(printed);
  } finally {
    await Deno.remove(temp, { recursive: true });
  }
}

async function main() {
  const flags = parseArgs(Deno.args, {
    string: ["output"],
    boolean: ["help"],
    unknown() {
      throw new Error(usage);
    },
  });
  if (flags.help) return console.log(usage);
  const release = resolve(
    Deno.env.get("CF_RELEASE_DIR") ??
      fromFileUrl(new URL("../../core/target/release", import.meta.url)),
  );
  const times = JSON.stringify({ load, times: await steadyLoad(release) });
  console.log(times);
  if (flags.output) await Deno.writeTextFile(flags.output, times + "\n");
}

if (import.meta.main) await main();
