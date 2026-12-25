/**
 * Checks that a server which runs the base commit's versions of its own
 * patterns (Home, Proposals and Profile) accepts the versions of this
 * checkout. A server saves them at its start. Where that is refused, it keeps
 * the earlier version, and only its log and `/health` say so.
 *
 * The task compiles the base commit's sources with that commit's compiler. A
 * test in `runtime/core/server/tests/system_update.rs` installs the plans and
 * then updates them with the code of the server's start.
 *
 *   deno task check-system-patterns [BASE]
 *
 * BASE is a revision, as for `compare-row-plans`.
 */

import { join } from "@std/path";

import { compilerPath } from "./check-row-patterns.ts";
import {
  baseCompiler,
  type Difference,
  must,
  withBaseTree,
} from "./compare-row-plans.ts";
import { REPO_ROOT } from "./pattern-files.ts";
import { defaultBase, git } from "./repository-files.ts";
import {
  compilerSources,
  systemPatternSources,
} from "./test-topology/cargo.ts";

/** Where the server's own patterns are, each in a directory of its name. */
const SYSTEM = "patterns/system";

/** An update that the server refused. */
export interface Refusal {
  /** The name that the pattern declares. */
  pattern: string;
  reason: string;
}

/** Reads the refusals that the server's test prints, one on each line. */
export function refusals(output: string): Refusal[] {
  return [...output.matchAll(/^refused (\w+): (.*)$/gm)].map(
    ([, pattern, reason]) => ({ pattern, reason }),
  );
}

/**
 * Returns the error for updates that were refused, each with the differences
 * between the two versions that a refusal can come from.
 */
export function fault(
  refused: { refusal: Refusal; differences: Difference[] }[],
  base: string,
): string {
  const entries = refused.flatMap(({ refusal, differences }) => [
    `- ${refusal.pattern}: ${refusal.reason}`,
    ...differences.map(({ kind, part, at }) =>
      `    ${kind}, ${part}${at === null ? "" : `: ${at}`}`
    ),
  ]);
  return [
    `A server that runs the version of ${base} of these patterns refuses the ` +
    "version of this change and keeps the earlier one:",
    ...entries,
    "Change the pattern or the compiler so that the update is accepted. If you " +
    "need the change as it is, bring it to a maintainer before you merge it.",
  ].join("\n");
}

/**
 * Compiles the entry `main.tsx` of both directories, the later one with the
 * lock of the earlier one, and returns the differences to look at first.
 * Returns none where the later one does not compile with that lock. The
 * refusal then says why.
 */
export async function urgentDifferences(
  [earlier, later]: [string, string],
  [before, after]: [string, string],
): Promise<Difference[]> {
  const temp = await Deno.makeTempDir({ prefix: "system-pattern-" });
  try {
    const [old, next] = [join(temp, "before"), join(temp, "after")];
    const entry = (dir: string) => ["--compile", join(dir, "main.tsx")];
    await must(before, [...entry(earlier), "--out-dir", old]);
    const lock = join(temp, "shared.lock");
    await Deno.copyFile(join(old, "root.lock"), lock);
    const args = [...entry(later), "--out-dir", next, "--lock", lock];
    if (!(await new Deno.Command(after, { args }).output()).success) return [];
    const compared: { differences: Difference[] } = JSON.parse(
      await must(after, ["--compare", old, next]),
    );
    return compared.differences.filter(({ urgent }) => urgent);
  } finally {
    await Deno.remove(temp, { recursive: true });
  }
}

/** Runs the server's test and returns the updates that it refused. */
async function update(compiler: string, patterns: string): Promise<Refusal[]> {
  const result = await new Deno.Command("cargo", {
    args: [
      "test",
      "--locked",
      "--workspace",
      "--test",
      "system_update",
      "--",
      "--ignored",
      "--nocapture",
    ],
    cwd: join(REPO_ROOT, "runtime/core"),
    env: { CF_BASE_COMPILER: compiler, CF_BASE_PATTERNS: patterns },
    stderr: "inherit",
  }).output();
  const output = new TextDecoder().decode(result.stdout);
  console.log(output);
  const refused = refusals(output);
  if (!result.success && refused.length === 0) {
    throw new Error("Cannot update the patterns of the base commit");
  }
  return refused;
}

async function main() {
  const named = Deno.args[0] ?? await defaultBase(git);
  const base = (await git("merge-base", named, "HEAD")).trim();
  const name = base.slice(0, 10);
  const changed = async (sources: string[]) =>
    (await git("diff", "--name-only", base, "--", ...sources)) !== "";
  if (!await changed(await systemPatternSources(REPO_ROOT))) {
    console.log(`The server and its patterns are those of ${name}.`);
    return;
  }
  const other = await changed(await compilerSources(REPO_ROOT));
  const refused: Parameters<typeof fault>[0] = [];
  await withBaseTree(base, async (tree) => {
    const after = await compilerPath();
    const before = other ? await baseCompiler(base, tree) : after;
    for (const refusal of await update(before, join(tree, SYSTEM))) {
      const directories = [tree, REPO_ROOT].map((root) =>
        join(root, SYSTEM, refusal.pattern.toLowerCase())
      ) as [string, string];
      const differences = await urgentDifferences(directories, [before, after]);
      refused.push({ refusal, differences });
    }
  });
  if (refused.length > 0) {
    console.error(fault(refused, name));
    Deno.exit(1);
  }
  console.log(`A server that runs the patterns of ${name} updates them.`);
}

if (import.meta.main) await main();
