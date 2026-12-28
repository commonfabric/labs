/**
 * Times what a pattern's author waits for: compiling it, checking it against a
 * server, and installing it in a new space.
 */

import { parseArgs } from "@std/cli/parse-args";
import { fromFileUrl, join } from "@std/path";
import { z } from "zod";

import { spread, summarize } from "./bench-stats.ts";
import { buildRelease } from "./bench-workloads.ts";

const usage = `deno task bench-patterns [--iterations 50] [--source DIR]
  [--output FILE]

Compiles, checks and installs a small and a large pattern with release builds of
cf and the compiler, each time in a new space of a local server. One round is
discarded first. --source names the directory that holds the patterns, which is
patterns/ of this checkout by default. --output writes the timings as JSON.
CF_RELEASE_DIR reuses release binaries.`;

/** The measured patterns, by the size that the timings name. */
export const patterns = {
  small: { entry: "apps/bookmarks/main.tsx", bindings: {} },
  large: { entry: "system/fabrichat/main.tsx", bindings: { attachments: [] } },
};

type Size = keyof typeof patterns;

/** What an author does with a pattern, in order. */
export const steps = ["compile", "check", "install"] as const;

type Step = typeof steps[number];

/** A program that ended with a failure. */
export class ProgramError extends Error {
  readonly #printed: string;

  constructor(command: string, args: string[], printed: string) {
    super(`${command} ${args.join(" ")} failed\n${printed}`);
    this.name = "ProgramError";
    this.#printed = printed;
  }

  /** What the program printed. */
  get printed(): string {
    return this.#printed;
  }
}

/** Runs a program and returns what it prints. */
export async function output(command: string, args: string[]): Promise<string> {
  const result = await new Deno.Command(command, { args }).output();
  const decoder = new TextDecoder();
  const text = decoder.decode(result.stdout);
  if (!result.success) {
    throw new ProgramError(command, args, text + decoder.decode(result.stderr));
  }
  return text;
}

const manifestSchema = z.object({ root: z.object({ planHash: z.string() }) });
const createdSchema = z.object({ address: z.string() });
const savedSchema = z.object({ lineage: z.string() });

/** A server on this machine, and the `cf` that talks to it. */
interface Deployment {
  /** Runs a `cf` command as a person who may create spaces. */
  cf: (...args: string[]) => Promise<string>;

  stop: () => Promise<void>;
}

/** Starts a server that keeps its spaces under `dir`. */
async function deploy(
  binary: string,
  dir: string,
  spaces: number,
): Promise<Deployment> {
  const key = join(dir, "author.key");
  const home = join(dir, "server");
  await output(binary, ["keygen", key]);
  await output(binary, [
    ...["init", home, "--creator-key", key],
    ...["--creator-limit", String(spaces), "--listen", "127.0.0.1:0"],
  ]);
  // The default limit of compiles a minute is lower than what one run needs.
  const config = join(home, "server.json");
  await Deno.writeTextFile(
    config,
    JSON.stringify({
      ...JSON.parse(await Deno.readTextFile(config)),
      compile: { per_minute: 100_000 },
    }),
  );
  const assets = join(dir, "assets");
  await Deno.mkdir(assets);
  const child = new Deno.Command(binary, {
    args: ["serve", home, "--assets", assets],
    stdout: "null",
    stderr: "piped",
  }).spawn();
  let running = true;
  const stopped = child.status.then(() => running = false);
  const address = Promise.withResolvers<string>();
  let log = "";
  const drained = child.stderr.pipeThrough(new TextDecoderStream()).pipeTo(
    new WritableStream({
      write(chunk) {
        log = (log + chunk).slice(-8192);
        const found = /^Compiled-row server listening on (\S+)\n/m.exec(log);
        if (found) address.resolve(found[1]);
      },
      close() {
        address.reject(new Error("The server stopped\n" + log));
      },
    }),
  );
  const origin = "ws://" + await address.promise;
  return {
    cf: (...args) =>
      output(binary, [
        ...["--server", origin, "--key", key],
        ...["--journal-dir", join(dir, "journal"), ...args],
      ]),
    async stop() {
      if (running) child.kill("SIGTERM");
      else console.error("The server stopped early\n" + log);
      await Promise.all([stopped, drained]);
    },
  };
}

/** A pattern that the programs cannot compile, check or install. */
export class PatternError extends Error {
  constructor(printed: string) {
    super(printed);
    this.name = "PatternError";
  }
}

/** Runs a step with a pattern. A program's failure is then the pattern's. */
export async function withPattern<T>(step: () => Promise<T>): Promise<T> {
  try {
    return await step();
  } catch (error) {
    if (error instanceof ProgramError) throw new PatternError(error.printed);
    throw error;
  }
}

/** The time in milliseconds that `action` takes, and what it returns. */
async function timed<T>(action: () => Promise<T>) {
  const start = performance.now();
  const value = await action();
  return { ms: performance.now() - start, value };
}

/** Takes each step once with the pattern at `entry`. */
async function round(
  { cf }: Deployment,
  compiler: string,
  root: string,
  { entry, bindings }: { entry: string; bindings: object },
  dir: string,
) {
  const path = join(root, entry);
  const compile = await withPattern(() =>
    timed(() =>
      output(compiler, ["--compile", path, "--root", root, "--out-dir", dir])
    )
  );
  const { address: space } = createdSchema.parse(
    JSON.parse(await cf("create")),
  );
  const source = [space, path, "--root", root, "--first"];
  const check = await withPattern(() => timed(() => cf("check", ...source)));
  const install = await withPattern(() =>
    timed(async () => {
      const saved = savedSchema.parse(JSON.parse(await cf("save", ...source)));
      await cf(
        ...["instantiate", space, saved.lineage],
        ...["--bindings", JSON.stringify(bindings)],
      );
    })
  );
  const manifest = manifestSchema.parse(
    JSON.parse(await Deno.readTextFile(join(dir, "manifest.json"))),
  );
  return {
    ms: { compile: compile.ms, check: check.ms, install: install.ms },
    planHash: manifest.root.planHash,
  };
}

/** The release programs that are timed, by name. */
export interface Programs {
  cf: string;
  "commonfabric-compiler": string;
}

/** Takes each step `iterations` times with the patterns under `source`. */
export async function timePatterns(
  programs: Programs,
  source: string,
  iterations: number,
) {
  const temp = await Deno.makeTempDir({ prefix: "bench-patterns-" });
  const sizes = Object.keys(patterns) as Size[];
  const samples = Object.fromEntries(
    sizes.map((size) => [size, { compile: [], check: [], install: [] }]),
  ) as unknown as Record<Size, Record<Step, number[]>>;
  const plans: Partial<Record<Size, string>> = {};
  try {
    const deployment = await deploy(
      programs.cf,
      temp,
      (iterations + 1) * sizes.length,
    );
    try {
      for (let i = 0; i <= iterations; i++) {
        for (const size of sizes) {
          const { ms, planHash } = await round(
            deployment,
            programs["commonfabric-compiler"],
            source,
            patterns[size],
            join(temp, `${size}-${i}`),
          );
          plans[size] = planHash;
          if (i === 0) continue;
          for (const step of steps) samples[size][step].push(ms[step]);
        }
      }
    } finally {
      await deployment.stop();
    }
  } finally {
    await Deno.remove(temp, { recursive: true });
  }

  return {
    iterations,
    patterns: Object.fromEntries(
      sizes.map((size) => [size, {
        entry: patterns[size].entry,
        planHash: plans[size],
        ...Object.fromEntries(
          steps.map((step) => {
            const values = samples[size][step];
            return [step, { ...summarize(values), ...spread(values) }];
          }),
        ),
      }]),
    ),
  };
}

async function main() {
  const flags = parseArgs(Deno.args, {
    string: ["iterations", "source", "output"],
    boolean: ["help"],
    default: { iterations: "50" },
    unknown() {
      throw new Error(usage);
    },
  });
  if (flags.help) return console.log(usage);
  const iterations = Number(flags.iterations);
  if (!Number.isInteger(iterations) || iterations < 1 || flags.source === "") {
    throw new Error(usage);
  }
  const source = flags.source ??
    fromFileUrl(new URL("../../../patterns", import.meta.url));
  const { binaries } = await buildRelease(false, false, true, false);
  const record = await timePatterns(
    {
      cf: binaries.cf,
      "commonfabric-compiler": binaries["commonfabric-compiler"],
    },
    source,
    iterations,
  );
  const text = JSON.stringify(record, null, 2) + "\n";
  console.log(text);
  if (flags.output) await Deno.writeTextFile(flags.output, text);
}

if (import.meta.main) await main();
