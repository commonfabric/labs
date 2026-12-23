/**
 * Compiles the patterns of the base commit with that commit's compiler and
 * with this checkout's, and reports how the plans differ. The source is the
 * same on both sides, so every difference comes from the compiler.
 *
 * The report fails nothing. A compiler change may relax a label, and a
 * reviewer has to see that it does.
 *
 *   deno task compare-row-plans [BASE]
 *
 * BASE is a revision, and the comparison is with the commit this checkout
 * branched from it at (default: upstream/main where that exists, and
 * origin/main otherwise).
 */

import { exists } from "@std/fs/exists";
import { dirname, join } from "@std/path";
import { encodeHex } from "@std/encoding/hex";

import { appendSummary } from "@commonfabric/ci/step-summary";

import {
  buildCompiler,
  compilerPath,
  rowEntries,
  type RowEntry,
} from "./check-row-patterns.ts";
import { ROW_PATTERNS_DIR } from "./package-layout.ts";
import { REPO_ROOT } from "./pattern-files.ts";
import { defaultBase, git } from "./repository-files.ts";
import { compilerSources } from "./test-topology/cargo.ts";

/** One difference, as `commonfabric-compiler --compare` prints it. */
export interface Difference {
  /** The plan's declaration, or `null` for a number of the shared lock. */
  plan: string | null;
  kind: string;
  part: string;
  at: string | null;
}

/** What the comparison found out about one entry. */
export interface Compared {
  file: string;
  differences: Difference[];

  /** The earlier plans that this checkout's verifier refuses, and why. */
  refused: { plan: string; reason: string }[];

  /** The later compiler's diagnostic, where it refuses the source. */
  failure?: string;
}

/** The compilers of a comparison, each the path of its program. */
export interface Compilers {
  before: string;
  after: string;

  /** Compares the two outputs. It has to be this checkout's own compiler. */
  comparer: string;
}

/**
 * What a reader looks at first. A label that became looser by accident, or a
 * field with other writers, is a security fault, and the other two stop
 * installed patterns.
 */
const URGENT = [
  "confidentiality relaxed",
  "integrity relaxed",
  "writers",
  "no longer compiles",
  "installed plan refused",
];

/** The most places that the report lists for one group of differences. */
const LISTED = 20;

async function run(
  command: string,
  args: string[],
  options: Deno.CommandOptions = {},
): Promise<{ success: boolean; stdout: string; stderr: string }> {
  const result = await new Deno.Command(command, { ...options, args }).output();
  const text = (bytes: Uint8Array) => new TextDecoder().decode(bytes);
  return {
    success: result.success,
    stdout: text(result.stdout),
    stderr: text(result.stderr),
  };
}

/** Runs a command that has to succeed, and returns what it prints. */
async function must(command: string, args: string[], cwd?: string) {
  const result = await run(command, args, { cwd });
  if (!result.success) {
    throw new Error(`${command} ${args.join(" ")} failed\n${result.stderr}`);
  }
  return result.stdout;
}

/** Compiles one entry with both compilers and compares what they wrote. */
async function compareEntry(
  { file, args, lock }: RowEntry,
  { before, after, comparer }: Compilers,
  temp: string,
): Promise<Compared> {
  const [old, next] = ["before", "after"].map((side) => join(temp, side, file));
  const first = [...args, "--out-dir", old];
  if (lock !== undefined) first.push("--check-lock", lock);
  await must(before, first);
  // The later compile starts from the lock that the earlier one wrote. Without
  // it, two compilers that number declarations differently would differ in
  // everything. A server compiles a stored bundle with its lock unchanged. Only
  // where that fails does the later compiler get to add numbers.
  await Deno.mkdir(next, { recursive: true });
  const shared = join(next, "shared.lock");
  await Deno.copyFile(join(old, "root.lock"), shared);
  const later = (mode: string) =>
    run(after, [...args, "--out-dir", next, mode, shared]);
  let compiled = await later("--check-lock");
  if (!compiled.success) compiled = await later("--lock");
  if (!compiled.success) {
    const failure = compiled.stderr.trim();
    return { file, differences: [], refused: [], failure };
  }
  const found = JSON.parse(await must(comparer, ["--compare", old, next]));
  return { file, differences: found.differences, refused: found.refused };
}

/** Compares every entry of the source tree at `root`. */
export async function compareRowPlans(
  root: string,
  compilers: Compilers,
): Promise<Compared[]> {
  const { entries } = await rowEntries(root);
  const temp = await Deno.makeTempDir({ prefix: "row-plans-" });
  try {
    const compared: Compared[] = [];
    const pending = entries.values();
    const worker = async () => {
      for (const entry of pending) {
        compared.push(await compareEntry(entry, compilers, temp));
      }
    };
    const workers = Math.min(navigator.hardwareConcurrency, 4);
    await Promise.all(Array.from({ length: workers }, worker));
    return compared.sort((a, b) => a.file < b.file ? -1 : 1);
  } finally {
    await Deno.remove(temp, { recursive: true });
  }
}

/** The differences of one kind in one part of a plan. */
interface Group {
  kind: string;
  part: string;

  /** The places of the differences, by the entry they are in. */
  files: Map<string, string[]>;
}

/** Groups the differences, with the kinds to look at first in front. */
function groups(compared: Compared[]): Group[] {
  const found = new Map<string, Group>();
  const add = (kind: string, part: string, file: string, place: string) => {
    const { files } = found.getOrInsertComputed(
      `${kind}\n${part}`,
      () => ({ kind, part, files: new Map() }),
    );
    files.getOrInsertComputed(file, () => []).push(place);
  };
  for (const { file, differences, refused, failure } of compared) {
    if (failure !== undefined) {
      add("no longer compiles", "", file, failure.split("\n")[0]);
    }
    for (const { plan, reason } of refused) {
      add("installed plan refused", "", file, `${plan}: ${reason}`);
    }
    for (const { plan, kind, part, at } of differences) {
      const place = [plan, at].filter((name) => name !== null).join(", ");
      add(kind, part, file, place);
    }
  }
  const rank = ({ kind }: Group) => {
    const index = URGENT.indexOf(kind);
    return index < 0 ? URGENT.length : index;
  };
  return [...found.values()].sort((a, b) =>
    rank(a) - rank(b) || a.kind.localeCompare(b.kind) ||
    b.files.size - a.files.size
  );
}

/** Writes the comparison as Markdown, with the kinds to look at first on top. */
export function report(compared: Compared[], base: string): string {
  const found = groups(compared);
  const changed = new Set(found.flatMap(({ files }) => [...files.keys()]));
  const lines = [
    "## Plans of unchanged patterns",
    "",
    `The compilers of \`${base}\` and of this change compiled the ` +
    `${compared.length} entries under \`${ROW_PATTERNS_DIR}/\` as they are ` +
    `at that commit. ${
      changed.size === 0
        ? "Every plan is the same."
        : `The plans of ${changed.size} differ.`
    }`,
  ];
  if (found.length === 0) return lines.join("\n") + "\n";
  lines.push(
    "",
    "| Difference | Part of the plan | Patterns | Places |",
    "| --- | --- | --- | --- |",
  );
  for (const { kind, part, files } of found) {
    const places = [...files.values()].flat().length;
    const name = URGENT.includes(kind) ? `**${kind}**` : kind;
    lines.push(`| ${name} | ${part} | ${files.size} | ${places} |`);
  }
  for (const { kind, part, files } of found) {
    if (kind === "generated code only") continue;
    const places = [...files].flatMap(([file, places]) =>
      places.map((place) => `- \`${file}\`: ${place}`)
    );
    const title = part === "" ? kind : `${kind}: ${part}`;
    lines.push("", `### ${title}`, "", places.slice(0, LISTED).join("\n"));
    if (places.length > LISTED) {
      lines.push(`- and ${places.length - LISTED} more`);
    }
  }
  return lines.join("\n") + "\n";
}

/** Returns a warning for each group that a reviewer has to look at. */
export function warnings(compared: Compared[]): string[] {
  return groups(compared)
    .filter(({ kind }) => URGENT.includes(kind))
    .map(({ kind, part, files }) =>
      `${kind}${part === "" ? "" : ` (${part})`} in ${files.size} unchanged ` +
      `${files.size === 1 ? "pattern" : "patterns"}: ` +
      [...files.keys()].slice(0, 5).join(", ") +
      (files.size > 5 ? ", …" : "")
    );
}

/**
 * Returns the compiler of the commit `base`, whose sources are in `tree`.
 * The program is kept under a hash of what it is built from, so a base commit
 * with the same compiler needs no build.
 */
async function baseCompiler(
  base: string,
  sources: string[],
  tree: string,
): Promise<string> {
  const listing = await git("ls-tree", "-r", base, "--", ...sources);
  const digest = await crypto.subtle.digest(
    "SHA-256",
    new TextEncoder().encode(listing),
  );
  const kept = join(REPO_ROOT, ".ci-cache/build/row-compiler-base");
  const program = join(kept, encodeHex(digest), "commonfabric-compiler");
  if (await exists(program)) return program;
  const target = join(tree, "target");
  const built = await buildCompiler(tree, target);
  if (await exists(kept)) await Deno.remove(kept, { recursive: true });
  await Deno.mkdir(dirname(program), { recursive: true });
  await Deno.copyFile(built, program);
  return program;
}

async function main() {
  const named = Deno.args[0] ?? await defaultBase(git);
  const base = (await git("merge-base", named, "HEAD")).trim();
  const sources = await compilerSources(REPO_ROOT);
  if ((await git("diff", "--name-only", base, "--", ...sources)) === "") {
    console.log(`The compiler is the one of ${base.slice(0, 10)}.`);
    return;
  }
  const tree = await Deno.makeTempDir({ prefix: "row-plans-base-" });
  try {
    const archive = join(tree, "base.tar");
    await git(
      "archive",
      `--output=${archive}`,
      base,
      "--",
      "runtime/core",
      "base/pattern-language",
      ROW_PATTERNS_DIR,
    );
    await must("tar", ["-xf", archive, "-C", tree]);
    await Deno.remove(archive);
    const after = await compilerPath();
    const before = await baseCompiler(base, sources, tree);
    const compared = await compareRowPlans(tree, {
      before,
      after,
      comparer: after,
    });
    const text = report(compared, base.slice(0, 10));
    console.log(text);
    appendSummary(text);
    if (Deno.env.get("GITHUB_ACTIONS") === "true") {
      for (const warning of warnings(compared)) {
        console.log(`::warning title=Plans of unchanged patterns::${warning}`);
      }
    }
  } finally {
    await Deno.remove(tree, { recursive: true });
  }
}

if (import.meta.main) await main();
