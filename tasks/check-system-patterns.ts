/**
 * Checks that a server which runs the base commit's versions of its own
 * patterns (Home, Proposals and Profile) accepts the versions of this
 * checkout. A server saves them at its start. Where that is refused, it keeps
 * the earlier version, and only its log and `/health` say so.
 *
 * A test in `runtime/core/server/tests/system_update.rs` compiles the base
 * commit's sources with that commit's compiler, installs the plans, and then
 * updates them with the code of the server's start.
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

/** What came of the update of one pattern. */
export interface Result {
  /** Its directory in {@link SYSTEM}. */
  directory: string;
  /** The name that the pattern declares. */
  pattern: string;
  /** Nothing is saved where the two commits have the same plan. */
  outcome: "updated" | "unchanged" | "refused" | "unchecked";
  /** Why the update was refused, or why there was none to check. */
  reason?: string;
}

/** Reads the results that the server's test prints, one on each line. */
export function results(output: string): Result[] {
  const lines = output.matchAll(
    /^(\w[\w-]*) (\w+) (updated|unchanged|refused|unchecked)(?:: (.*))?$/gm,
  );
  return [...lines].map(([, directory, pattern, outcome, reason]) => ({
    directory,
    pattern,
    outcome: outcome as Result["outcome"],
    ...(reason === undefined ? {} : { reason }),
  }));
}

/**
 * Returns the error for updates that were refused, each with the differences
 * between the two versions that a refusal can come from.
 */
export function fault(
  refused: { refusal: Result; differences: Difference[] }[],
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
 * lock of the earlier one, and returns the differences between their
 * declarations, the urgent ones first. Returns none where the later one does
 * not compile with that lock. The refusal then says why.
 */
export async function declaredDifferences(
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
    const declared = compared.differences.filter(({ kind }) => kind !== "code");
    return declared.sort((a, b) => Number(b.urgent) - Number(a.urgent));
  } finally {
    await Deno.remove(temp, { recursive: true });
  }
}

/** Runs the server's test and returns its results. */
async function update(compiler: string, patterns: string): Promise<Result[]> {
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
  const found = results(output);
  const refused = found.some(({ outcome }) => outcome === "refused");
  if (found.length === 0 || result.success === refused) {
    throw new Error("Cannot update the patterns of the base commit");
  }
  return found;
}

async function main() {
  // Only for this branch, which is never merged.
  for (const older of ["08fa7a23e2", "267d2f1d37", "27b4320b35", "d77ddedb0c", "14ad211e19"]) {
    const sha = (await git("rev-parse", older)).trim();
    await withBaseTree(sha, async (tree) => {
      const before = await baseCompiler(sha, tree);
      const found = await update(before, join(tree, SYSTEM));
      for (const { pattern, outcome, reason } of found) {
        console.log(`MATRIX ${older} ${pattern} ${outcome} ${reason ?? ""}`);
      }
    }).catch((error) => console.log(`MATRIX ${older} failed: ${error} ${error.cause ?? ""}`));
  }
  const named = Deno.args[0] ?? await defaultBase(git);
  const base = (await git("merge-base", named, "HEAD")).trim();
  const name = base.slice(0, 10);
  const changed = async (sources: string[]) =>
    (await git("diff", "--name-only", base, "--", ...sources)) !== "";
  const sources = await systemPatternSources(REPO_ROOT);
  if (!await changed(sources)) {
    console.log(`The server's patterns are those of ${name}.`);
    return;
  }
  const other = await changed(await compilerSources(REPO_ROOT));
  const refused: Parameters<typeof fault>[0] = [];
  await withBaseTree(base, async (tree) => {
    const after = await compilerPath();
    const before = other ? await baseCompiler(base, tree) : after;
    for (const result of await update(before, join(tree, SYSTEM))) {
      const { directory, pattern, outcome, reason } = result;
      if (!sources.includes(`${SYSTEM}/${directory}/`)) {
        throw new Error(`Add ${directory} to systemPatternInputs()`);
      }
      console.log(`${pattern}, from the version of ${name}: ${outcome}`);
      if (outcome === "unchecked" && Deno.env.get("GITHUB_ACTIONS")) {
        console.log(`::warning title=Update of ${pattern}::${reason}`);
      }
      if (outcome !== "refused") continue;
      const directories = [tree, REPO_ROOT].map((root) =>
        join(root, SYSTEM, directory)
      ) as [string, string];
      const differences = await declaredDifferences(
        directories,
        [before, after],
      );
      refused.push({ refusal: result, differences });
    }
  });
  if (refused.length > 0) {
    console.error(fault(refused, name));
    Deno.exit(1);
  }
}

if (import.meta.main) await main();
