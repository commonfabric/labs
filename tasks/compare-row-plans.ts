/**
 * Compiles the patterns of the base commit, and those of the language survey
 * that tests install, with that commit's compiler and with this checkout's,
 * and reports how the plans differ. The source is the same on both sides, so
 * every difference comes from the compiler.
 *
 * A difference fails nothing by itself. A compiler change may relax a label,
 * and a reviewer has to see that it does. The task fails where it cannot
 * compare, where the comparison finds something and the compiler has no higher
 * version, where it finds an urgent kind or a refusal that the line of the new
 * version does not name, and where an earlier version no longer has its line.
 * Only the version tells whether an installed plan comes from an earlier
 * compiler, also where the change is in the verifier.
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
import { sha256 } from "@commonfabric/content-hash";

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

  /** Whether a reviewer has to look at this kind first. */
  urgent: boolean;
  part: string;
  at: string | null;
}

/** What the comparison found out about one entry. */
export interface Compared {
  file: string;
  differences: Difference[];

  /** The earlier plans that this checkout's verifier refuses, and why. */
  refused: { plan: string; reason: string }[];

  /** The base compiler's diagnostic. Then nothing was compared. */
  uncompared?: string;

  /**
   * The later compiler's diagnostic for the source with the earlier lock
   * unchanged, as a server compiles the bundle of an installed pattern.
   */
  relocked?: string;

  /** The later compiler's diagnostic where it may also add to the lock. */
  failure?: string;
}

/** The compilers of a comparison, each the path of its program. */
export interface Compilers {
  before: string;
  after: string;

  /** Compares the two outputs. It has to be this checkout's own compiler. */
  comparer: string;
}

/** The list whose length is the compiler's version. */
const VERSIONS = "runtime/core/compiler/src/version.rs";

/** The name of a refusal in a line of the version list. */
const REFUSED = "refused";

/**
 * Said where a label of stored data became looser.
 *
 * TODO(seefeldb): Remove this once a handler that reads a value and writes it
 * back is no longer refused because of the label that the value was stored
 * with.
 */
const LOOSER =
  "This change loosens a label of stored data. Do not merge it before " +
  "handlers can write back values stored under the old label.";

/** The parts of a plan whose labels are stored with the data. */
const STORED = ["existence", "field type", "floor", "scope", "write ceiling"];

/** The kind of a difference that the comparison did not look into. */
const CODE = "code";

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
export async function must(command: string, args: string[], cwd?: string) {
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
  const nothing: Compared = { file, differences: [], refused: [] };
  const first = [...args, "--out-dir", old];
  if (lock !== undefined) first.push("--check-lock", lock);
  const earlier = await run(before, first);
  if (!earlier.success) {
    return { ...nothing, uncompared: earlier.stderr.trim() };
  }
  // The later compile starts from the lock that the earlier one wrote. Without
  // it, two compilers that number declarations differently would differ in
  // everything. A server compiles a stored bundle with its lock unchanged. Only
  // where that fails does the later compiler get to add numbers.
  await Deno.mkdir(next, { recursive: true });
  const shared = join(next, "shared.lock");
  await Deno.copyFile(join(old, "root.lock"), shared);
  const later = (mode: string) =>
    run(after, [...args, "--out-dir", next, mode, shared]);
  let compiled = await later("--stored-lock");
  let relocked;
  if (!compiled.success) {
    relocked = { relocked: compiled.stderr.trim() };
    compiled = await later("--lock");
    if (!compiled.success) {
      return { ...nothing, failure: compiled.stderr.trim() };
    }
  }
  const found = JSON.parse(await must(comparer, ["--compare", old, next]));
  return { ...nothing, ...found, ...relocked };
}

const SURVEY_DIR = "base/pattern-language/survey";

/** The directories to compare. The compiler refuses the rest of the survey. */
const SURVEYED = [
  "chat-extensions",
  "fabrichat",
  "home",
  "lunch-poll",
  "topics",
];

/** Lists the entries of the language survey in the source tree at `root`. */
async function surveyEntries(root: string): Promise<RowEntry[]> {
  const entries = [];
  for (const name of SURVEYED) {
    const dir = join(SURVEY_DIR, name);
    if (!await exists(join(root, dir))) continue;
    for await (const { name } of Deno.readDir(join(root, dir))) {
      // The interfaces hold no pattern. The entries import them.
      if (!/\.tsx?$/.test(name) || name === "interfaces.ts") continue;
      const file = join(dir, name);
      entries.push({ file, args: ["--compile", join(root, file)] });
    }
  }
  return entries;
}

/** Compares every entry of the source tree at `root`. */
export async function compareRowPlans(
  root: string,
  compilers: Compilers,
): Promise<Compared[]> {
  const entries = [
    ...(await rowEntries(root)).entries,
    ...await surveyEntries(root),
  ];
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
    // Each one has to end before its files can be removed.
    const ended = await Promise.allSettled(
      Array.from({ length: workers }, worker),
    );
    for (const end of ended) if (end.status === "rejected") throw end.reason;
    const refusals = compared.map(({ uncompared }) => uncompared);
    if (entries.length > 0 && !refusals.includes(undefined)) {
      throw new Error(
        `The base compiler refuses every pattern\n${refusals[0]}`,
      );
    }
    return compared.sort((a, b) => a.file < b.file ? -1 : 1);
  } finally {
    await Deno.remove(temp, { recursive: true });
  }
}

/** The differences of one kind in one part of a plan. */
interface Group {
  kind: string;
  urgent: boolean;
  part: string;

  /** The places of the differences, by the entry they are in. */
  files: Map<string, string[]>;
}

/** Groups the differences, with the kinds to look at first in front. */
function groups(compared: Compared[]): Group[] {
  const found = new Map<string, Group>();
  const add = (
    kind: string,
    urgent: boolean,
    part: string,
    file: string,
    place: string,
  ) => {
    const { files } = found.getOrInsertComputed(
      `${kind}\n${part}`,
      () => ({ kind, urgent, part, files: new Map() }),
    );
    files.getOrInsertComputed(file, () => []).push(place);
  };
  for (const entry of compared) {
    const { file, differences, refused } = entry;
    for (
      const [kind, diagnostic] of [
        ["not compared, refused by the base compiler", entry.uncompared],
        ["refused by the new compiler", entry.failure],
        ["refused with the lock of an installed pattern", entry.relocked],
      ]
    ) {
      if (kind !== undefined && diagnostic !== undefined) {
        add(kind, true, "", file, diagnostic.split("\n")[0]);
      }
    }
    for (const { plan, reason } of refused) {
      add("installed plan refused", true, "", file, `${plan}: ${reason}`);
    }
    for (const { plan, kind, urgent, part, at } of differences) {
      const place = [plan, at].filter((name) => name !== null).join(", ");
      add(kind, urgent, part, file, place);
    }
  }
  const rank = ({ kind, urgent }: Group) => urgent ? 0 : kind === CODE ? 2 : 1;
  return [...found.values()].sort((a, b) =>
    rank(a) - rank(b) || a.kind.localeCompare(b.kind) ||
    b.files.size - a.files.size
  );
}

/**
 * Writes the comparison as Markdown, with the kinds to look at first on top.
 * It lists all places of those, and at most `listed` of every other group.
 */
export function report(
  compared: Compared[],
  base: string,
  listed = Infinity,
): string {
  const found = groups(compared);
  const files = new Set(found.flatMap(({ files }) => [...files.keys()]));
  const changed = compared.filter((entry) => entry.differences.length > 0);
  const refused = files.size - changed.length;
  const lines = [
    "## Plans of unchanged patterns",
    "",
    `The compilers of \`${base}\` and of this change compiled the ` +
    `${compared.length} entries under \`${ROW_PATTERNS_DIR}/\` and ` +
    `\`${SURVEY_DIR}/\` as they are at that commit. ${
      found.length === 0
        ? "Every plan is the same."
        : `The plans of ${changed.length} differ.`
    }${
      refused > 0 ? ` A compiler or the verifier refused ${refused} more.` : ""
    }`,
  ];
  if (found.length === 0) return lines.join("\n") + "\n";
  lines.push(
    "",
    "| Difference | Part of the plan | Patterns | Places |",
    "| --- | --- | --- | --- |",
  );
  for (const { kind, urgent, part, files } of found) {
    const places = [...files.values()].flat().length;
    const name = urgent ? `**${kind}**` : kind;
    lines.push(`| ${name} | ${part} | ${files.size} | ${places} |`);
  }
  if (found.some(({ kind }) => kind === CODE)) {
    lines.push(
      "",
      "`code` means that the bytes of this part differ and that the " +
        "comparison did not look into it. It can be another numbering, or " +
        "another value that a function computes or that a page shows, sends " +
        "or passes on.",
    );
  }
  for (const { kind, urgent, part, files } of found) {
    if (kind === CODE) continue;
    const places = [...files].flatMap(([file, places]) =>
      places.map((place) => `- \`${file}\`: ${place}`)
    );
    const title = part === "" ? kind : `${kind}: ${part}`;
    const shown = places.slice(0, urgent ? Infinity : listed);
    lines.push("", `### ${title}`, "", shown.join("\n"));
    if (places.length > shown.length) {
      lines.push(`- and ${places.length - shown.length} more, in the log`);
    }
  }
  return lines.join("\n") + "\n";
}

/** Returns a list that names the first five of `files`. */
function firstFew(files: Iterable<string>): string {
  const all = [...files];
  return all.slice(0, 5).join(", ") +
    (all.length > 5 ? ` and ${all.length - 5} more` : "");
}

/** Returns a warning for each group that a reviewer has to look at. */
export function warnings(compared: Compared[]): string[] {
  return groups(compared)
    .filter(({ urgent }) => urgent)
    .map(({ kind, part, files }) =>
      `${kind}${part === "" ? "" : ` (${part})`} in ${files.size} unchanged ` +
      `${files.size === 1 ? "pattern" : "patterns"}: ${firstFew(files.keys())}`
    );
}

/**
 * Returns the effects that a change has to name, by name, with the patterns of
 * each: the kinds of difference to look at first, and a refusal.
 */
function effects(compared: Compared[]): Map<string, Set<string>> {
  const found = new Map<string, Set<string>>();
  const add = (name: string, file: string) =>
    found.getOrInsertComputed(name, () => new Set()).add(file);
  for (const entry of compared) {
    for (const { kind, urgent } of entry.differences) {
      if (urgent) add(kind, entry.file);
    }
    if (isRefused(entry)) add(REFUSED, entry.file);
  }
  return new Map([...found].sort(([a], [b]) => a.localeCompare(b)));
}

/** Whether the changed compiler or its verifier refuses the entry. */
function isRefused({ refused, failure, relocked }: Compared): boolean {
  return refused.length > 0 || failure !== undefined || relocked !== undefined;
}

/**
 * Returns the lines of the compiler's version list in the sources under `root`,
 * one for each change of plans. Sources from before the list have none. Refuses
 * a list that holds anything else, since a comment there could pass for a line.
 */
export async function planChanges(root: string): Promise<string[]> {
  const path = join(root, VERSIONS);
  if (!await exists(path)) return [];
  const source = await Deno.readTextFile(path);
  const list = source.match(
    /const PLAN_CHANGES[^=]*= &\[\n([^]*?)\n\];/,
  )?.[1];
  if (list === undefined) {
    throw new Error(`\`${VERSIONS}\` has no \`PLAN_CHANGES\``);
  }
  return list.split("\n").map((line) => {
    const change = line.match(/^ {4}"((?:[^"\\]|\\.)*)",$/)?.[1];
    if (change === undefined) {
      throw new Error(
        `\`PLAN_CHANGES\` in \`${VERSIONS}\` holds \`${line.trim()}\`. ` +
          "Write each change as one string on one line, and nothing else.",
      );
    }
    return change;
  });
}

/**
 * Returns what is wrong with the version list `after` of a change to a compiler
 * with the list `before`, or `undefined`.
 */
export function versionFault(
  before: string[],
  after: string[],
  compared: Compared[],
): string | undefined {
  const lost = before.find((line, index) => after[index] !== line);
  if (lost !== undefined) {
    return `The line "${lost}" of \`PLAN_CHANGES\` in \`${VERSIONS}\` is ` +
      "missing, changed or moved. Stored plans can name its version, so lines " +
      "are only ever added at the end, also by a revert.";
  }
  const found = compared.some((entry) =>
    entry.differences.length > 0 || isRefused(entry)
  );
  const added = after.slice(before.length);
  const all = effects(compared);
  const names = / \[([^\]]*)\]$/;
  const named = (lines: string[]) =>
    new Set(lines.flatMap((line) => line.match(names)?.[1].split(", ") ?? []));
  const missing = [...all].filter(([name]) => !named(added).has(name));
  if (!found || added.length > 0 && missing.length === 0) return;
  const others = named(added.slice(0, -1));
  const own = [...all.keys()].filter((name) => !others.has(name));
  const line = (added.at(-1) ?? "<What changes.>").replace(names, "") +
    (own.length === 0 ? "" : ` [${own.join(", ")}]`);
  const looser = compared.some(({ differences }) =>
    differences.some(({ kind, part }) =>
      kind === "confidentiality relaxed" && STORED.includes(part)
    )
  );
  const [fault, act] = added.length === 0
    ? ["the compiler has no new version.", "add"]
    : ["its line in the version list does not name:", "use"];
  return [
    "This change gives other plans for unchanged patterns, or refuses them, " +
    `and ${fault}`,
    ...missing.map(([name, files]) => `- ${name}: ${firstFew(files)}`),
    `If that is not intended, correct the compiler. If it is, ${act} this as ` +
    `the last line of \`PLAN_CHANGES\` in \`${VERSIONS}\`:`,
    `    "${line}",`,
    ...(looser ? [LOOSER] : []),
  ].join("\n");
}

/** Throws where `versionFault()` finds one between two trees of sources. */
export async function checkVersion(
  base: string,
  changed: string,
  compared: Compared[],
) {
  const fault = versionFault(
    await planChanges(base),
    await planChanges(changed),
    compared,
  );
  if (fault !== undefined) throw new Error(fault);
}

/**
 * Calls `use` with a directory that holds the sources of the compiler and of
 * the patterns at the commit `base`, and removes it afterwards.
 */
export async function withBaseTree(
  base: string,
  use: (tree: string) => Promise<void>,
) {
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
    await use(tree);
  } finally {
    await Deno.remove(tree, { recursive: true });
  }
}

/**
 * Returns the compiler of the commit `base`, whose sources are in `tree`.
 * The program is kept under a hash of what it is built from, so a base commit
 * with the same compiler needs no build.
 */
export async function baseCompiler(
  base: string,
  tree: string,
): Promise<string> {
  // The base's own list, which can name a crate that this checkout moved.
  const sources = await compilerSources(tree);
  const listing = await git("ls-tree", "-r", base, "--", ...sources);
  const key = encodeHex(sha256(new TextEncoder().encode(listing)));
  const kept = join(REPO_ROOT, ".ci-cache/build/row-compiler-base");
  const program = join(kept, key, "commonfabric-compiler");
  if (await exists(program)) return program;
  const built = await buildCompiler(tree, join(tree, "target")).catch(
    (error) => {
      throw new Error(`Cannot build the compiler of ${base}`, { cause: error });
    },
  );
  if (await exists(kept)) await Deno.remove(kept, { recursive: true });
  await Deno.mkdir(dirname(program), { recursive: true });
  // An interrupted copy must not be taken for the program.
  await Deno.copyFile(built, `${program}.part`);
  await Deno.rename(`${program}.part`, program);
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
  await withBaseTree(base, async (tree) => {
    const after = await compilerPath();
    const before = await baseCompiler(base, tree);
    const compared = await compareRowPlans(tree, {
      before,
      after,
      comparer: after,
    });
    const name = base.slice(0, 10);
    console.log(report(compared, name));
    appendSummary(report(compared, name, 20));
    if (Deno.env.get("GITHUB_ACTIONS") === "true") {
      for (const warning of warnings(compared)) {
        console.log(`::warning title=Plans of unchanged patterns::${warning}`);
      }
    }
    await checkVersion(tree, REPO_ROOT, compared);
  });
}

if (import.meta.main) await main();
