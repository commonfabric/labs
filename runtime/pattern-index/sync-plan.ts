/**
 * The plan step of a repository sync: compiles every pattern entry the
 * repository holds and writes the plan the publish step reads. The action at
 * `.github/actions/pattern-index-sync` runs it; `src/repo-sync.ts` says why a
 * sync runs as two steps in two jobs.
 *
 *   deno run --frozen --allow-read --allow-write --allow-env --allow-net \
 *     --allow-ffi --allow-run=git runtime/pattern-index/sync-plan.ts \
 *     --repo-root <dir> --program-root <dir> --include '<glob>' \
 *     [--include ...] [--exclude '<glob>' ...] --out <plan.json> \
 *     [--summary <file>] [--moves-table <path>]
 *
 * `--moves-table` names where the repository records how its patterns
 * moved, relative to its root. Each entry's former paths are then in the
 * plan, so a moved file continues its old path's lineage. Without it there
 * are no moves to follow. A module table is imported, so its top-level code
 * runs here, with this step's permissions: name only a module the repository
 * trusts as it trusts its own build, or a JSON file.
 *
 * It holds no credential and contacts no index, so it is also the dry run.
 * It compiles in a runtime with in-memory storage, writing nothing to any
 * fabric. The flags that bear on a pattern's identity are the ones this Labs
 * build defaults to, as a shell built from the same commit uses, with any
 * `EXPERIMENTAL_*` variable in the environment winning, as it does for `cf`.
 *
 * Exits 0 when it wrote a plan, even one recording failed entries: the
 * publish step reports those, and fails. Exits 1 when it could not plan, and
 * 2 for a usage error.
 */

import { parseArgs } from "@std/cli/parse-args";
import { join, resolve, toFileUrl } from "@std/path";
import { Identity } from "@commonfabric/identity";
import { experimentalOptionsFromEnv, Runtime } from "@commonfabric/runner";
import { resolveLocalProgram } from "@commonfabric/runner/local-program.deno";
import { StorageManager } from "@commonfabric/runner/storage/cache.deno";
import { compileProgram } from "./src/publish.ts";
import { formerPathsIn, type MovesTable, planRepo } from "./src/repo-plan.ts";
import type { RepoSyncPlan } from "./src/repo-sync.ts";

/** The repository's tracked files, relative to its root. */
const gitTrackedFiles = async (repoRoot: string): Promise<string[]> => {
  const { code, stdout, stderr } = await new Deno.Command("git", {
    args: ["-C", repoRoot, "ls-files", "-z"],
    stdout: "piped",
    stderr: "piped",
  }).output();
  if (code !== 0) {
    throw new Error(
      `git ls-files failed in ${repoRoot}: ${new TextDecoder().decode(stderr)}`,
    );
  }
  return new TextDecoder().decode(stdout).split("\0").filter((path) =>
    path !== ""
  );
};

/**
 * Why `value` is not a table of moves (former paths to current ones), or
 * undefined when it is. A path is never empty, and a directory moves only to
 * a directory: a pair whose trailing `/` disagree would match no file, and
 * the history of every file it meant would be lost with the job still green.
 */
const movesTableProblem = (value: unknown): string | undefined => {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return "it holds no table of moves (former path to current path)";
  }
  for (const [from, to] of Object.entries(value)) {
    if (typeof to !== "string") return `${from} moves to something not a path`;
    if (from === "" || to === "") return "it names an empty path";
    if (from.endsWith("/") !== to.endsWith("/")) {
      return `${from} and ${to} must both end in / to move a directory`;
    }
  }
  return undefined;
};

/**
 * The repository's table of moves at `table`, relative to its root: a JSON
 * object, or a module exporting `MOVED_PATTERN_KEYS`. It is read from the
 * repository being synced, never from this Labs, which a vendoring
 * repository runs from but whose moves are not its own.
 *
 * @throws Error when there is no file there, or it holds no such table: a
 *   table named and not found would otherwise lose every move's history
 *   with the job still green.
 */
const repositoryMoves = async (
  repoRoot: string,
  table: string,
): Promise<MovesTable> => {
  const path = join(repoRoot, table);
  const moves: unknown = path.endsWith(".json")
    ? JSON.parse(await Deno.readTextFile(path))
    : (await import(toFileUrl(path).href)).MOVED_PATTERN_KEYS;
  const problem = movesTableProblem(moves);
  if (problem !== undefined) throw new Error(`${table}: ${problem}`);
  return moves as MovesTable;
};

/** What a plan holds, for the job summary. */
const planMarkdown = (plan: RepoSyncPlan): string => {
  const withStatus = (status: string) =>
    plan.entries.filter((entry) => entry.status === status).length;
  const lines = [
    "## Pattern index sync: plan",
    "",
    `${plan.entries.length} entries: ${withStatus("compiled")} compiled, ` +
    `${withStatus("undescribed")} without a description, ` +
    `${withStatus("failed")} failed.`,
  ];
  for (const entry of plan.entries) {
    if (entry.status === "failed") {
      lines.push(`- \`${entry.path}\` failed: ${entry.reason}`);
    }
  }
  return lines.join("\n") + "\n";
};

/**
 * `step` for the entry at `path`, its error also written to stderr with its
 * stack. The plan keeps only an error's message, which can leave the cause
 * unfindable: an error thrown while the sandbox is set up names the property
 * it failed on, but not how it got there. A CI log keeps stderr.
 */
const reportingFailure = async <T>(
  path: string,
  step: () => Promise<T>,
): Promise<T> => {
  try {
    return await step();
  } catch (error) {
    console.error(`sync-plan: ${path} failed:`);
    console.error(error);
    throw error;
  }
};

const main = async (): Promise<number> => {
  const flags = parseArgs(Deno.args, {
    string: [
      "repo-root",
      "program-root",
      "include",
      "exclude",
      "out",
      "summary",
      "moves-table",
    ],
    collect: ["include", "exclude"],
  });
  const programRoot = flags["program-root"];
  const out = flags.out;
  if (programRoot === undefined || out === undefined) {
    console.error("sync-plan: --program-root and --out are required");
    return 2;
  }
  if (flags.include.length === 0) {
    console.error("sync-plan: at least one --include is required");
    return 2;
  }
  const repoRoot = resolve(flags["repo-root"] ?? ".");
  const movesTable = flags["moves-table"];
  // An empty name is a table named and not found, not the absence of one.
  const moves = movesTable === undefined
    ? undefined
    : await repositoryMoves(repoRoot, movesTable);
  const signer = await Identity.generate();
  const storageManager = StorageManager.emulate({ as: signer });
  const runtime = new Runtime({
    // Never contacted: a compile reads only the program it is handed.
    apiUrl: new URL("http://pattern-index-sync.invalid"),
    storageManager,
    experimental: experimentalOptionsFromEnv(Deno.env.get, "sync-plan"),
  });
  try {
    const plan = await planRepo(
      {
        repoRoot,
        programRoot,
        include: flags.include,
        exclude: flags.exclude,
        ...(moves === undefined
          ? {}
          : { formerPaths: formerPathsIn(programRoot, moves) }),
      },
      {
        trackedFiles: () => gitTrackedFiles(repoRoot),
        readTextFile: (path) => Deno.readTextFile(path),
        resolveProgram: (entry, root) =>
          reportingFailure(entry, () =>
            resolveLocalProgram(
              (resolver) => runtime.harness.resolve(resolver),
              { main: entry, root },
            )),
        compileProgram: (program) =>
          reportingFailure(
            program.main,
            () => compileProgram(runtime, signer.did(), program),
          ),
        experimental: runtime.experimental,
      },
    );
    await Deno.writeTextFile(out, JSON.stringify(plan));
    const markdown = planMarkdown(plan);
    console.log(markdown);
    if (flags.summary !== undefined) {
      await Deno.writeTextFile(flags.summary, markdown, { append: true });
    }
    return 0;
  } finally {
    await runtime.dispose();
    await storageManager.close();
  }
};

if (import.meta.main) Deno.exit(await main());
