/**
 * The set of authored pattern entry files in the repository, and the baselines
 * recorded for them.
 *
 * Shared by `cfcheck.ts` (type-checks them) and `pattern-compat.ts` (proves
 * each one can still be applied over its deployed predecessors). The two must
 * agree on the set: a file cfcheck compiles but pattern-compat skips is a
 * pattern that can ship without an updatability proof. Compiled-row sources
 * have their own collector for `check-row-patterns.ts`.
 */

import { walk } from "@std/fs/walk";
import { fromFileUrl } from "@std/path/from-file-url";
import { join } from "@std/path/join";
import { relative } from "@std/path/relative";

import { currentPatternKey } from "@commonfabric/runner";

import { CONNECTOR_PATTERN_SOURCES } from "../connectors/pattern-sources.ts";
import { ROW_PATTERNS_DIR } from "./package-layout.ts";

/** The repository root, absolute, whatever directory a task was started in. */
export const REPO_ROOT = fromFileUrl(new URL("..", import.meta.url)).replace(
  /\/$/,
  "",
);

export const PATTERNS_DIR = "patterns";

/** The recorded contracts of every pattern, one directory per pattern key. */
export const BASELINES_DIR = `${PATTERNS_DIR}/baselines`;

/** A source tree whose authored modules are checked as patterns. */
export interface PatternTree {
  /** Repository-relative directory containing the source modules. */
  readonly directory: string;

  /** Baseline-key prefix when the source tree is outside `PATTERNS_DIR`. */
  readonly keyPrefix?: string;

  /** Program root allowed to resolve the tree's local imports. */
  readonly programRoot?: string;
}

/** The trees shared by `cfcheck` and the deployment compatibility check. */
export const PATTERN_TREES: readonly PatternTree[] = [
  ...CONNECTOR_PATTERN_SOURCES.map((source) => ({
    ...source,
    programRoot: ".",
  })),
];

/**
 * Exclusions are expressed relative to the patterns root, not to the repo
 * root, so they hold whatever directory the walk is rooted at — an absolute
 * path, or a relative one from a different working directory. Anchoring them
 * to `patterns/...` instead would silently stop excluding anything
 * the moment a caller passed an absolute directory.
 */
const NON_PATTERN_FILES = new Set([
  "mod.ts",
]);

/** The file names of an iframe pattern's browser-only guest sources. */
const IFRAME_GUEST_BASENAMES = new Set([
  "guest.ts",
  "guest.tsx",
]);

/** The file names in an iframe pattern's directory that are not entries. */
const NON_PATTERN_BASENAMES = new Set([
  "contract.ts",
  ...IFRAME_GUEST_BASENAMES,
]);

const NON_PATTERN_PREFIXES = [
  "integration/",
  "tools/",
  // The Topics board's command-line client, a Deno program beside the pattern.
  "apps/topics/tools/",
];

/** Use repository separators for keys shared across operating systems. */
export function normalizePatternPath(path: string): string {
  return path.replaceAll("\\", "/");
}

/**
 * A pattern's identity in the baseline tree: its path relative to the patterns
 * root, e.g. `system/home/home.tsx`. This is also the suffix of the toolshed route
 * that serves it (`/api/patterns/system/home/home.tsx`), which is what the updater
 * resolves against — so a baseline directory is named by the same string the
 * update mechanism keys on.
 */
export function patternKey(path: string, patternsDir?: string): string {
  const normalizedPath = normalizePatternPath(path);
  if (patternsDir !== undefined) {
    const prefix = `${normalizePatternPath(patternsDir)}/`;
    return normalizedPath.startsWith(prefix)
      ? normalizedPath.slice(prefix.length)
      : normalizedPath;
  }
  if (normalizedPath.startsWith(`${PATTERNS_DIR}/`)) {
    return normalizedPath.slice(PATTERNS_DIR.length + 1);
  }
  for (const tree of PATTERN_TREES) {
    const prefix = `${tree.directory}/`;
    if (!normalizedPath.startsWith(prefix)) continue;
    const relative = normalizedPath.slice(prefix.length);
    return tree.keyPrefix === undefined
      ? relative
      : `${tree.keyPrefix}/${relative}`;
  }
  return normalizedPath;
}

/** Whether a pattern path or its deployed key contains a filter. */
export function matchesPatternFilter(path: string, filter: string): boolean {
  const normalizedPath = normalizePatternPath(path);
  const normalizedFilter = normalizePatternPath(filter);
  return normalizedPath.includes(normalizedFilter) ||
    patternKey(normalizedPath).includes(normalizedFilter);
}

/** Repository-relative source path for a compatibility-baseline key. */
export function patternPath(key: string): string {
  for (const tree of PATTERN_TREES) {
    if (tree.keyPrefix === undefined) continue;
    const prefix = `${tree.keyPrefix}/`;
    if (key.startsWith(prefix)) {
      return `${tree.directory}/${key.slice(prefix.length)}`;
    }
  }
  return `${PATTERNS_DIR}/${key}`;
}

/** Source root containing a repository-relative pattern path. */
export function patternRoot(path: string): string {
  const normalizedPath = normalizePatternPath(path);
  return PATTERN_TREES.find((tree) =>
    normalizedPath === tree.directory ||
    normalizedPath.startsWith(`${tree.directory}/`)
  )?.programRoot ?? PATTERNS_DIR;
}

/** Whether a path under the patterns root is an authored pattern entry. */
export function isPatternSource(
  path: string,
  patternsDir = PATTERNS_DIR,
): boolean {
  if (!path.endsWith(".ts") && !path.endsWith(".tsx")) return false;
  if (path.endsWith(".test.ts") || path.endsWith(".test.tsx")) return false;
  const normalized = normalizePatternPath(path).replace(/^\.\//, "");
  if (
    normalized.split("/").includes("patterns-legacy") ||
    normalized.startsWith(`${ROW_PATTERNS_DIR}/`) ||
    normalized.startsWith(
      `${normalizePatternPath(REPO_ROOT)}/${ROW_PATTERNS_DIR}/`,
    )
  ) return false;
  const key = patternKey(path, patternsDir);
  if (NON_PATTERN_FILES.has(key)) return false;
  const fileName = iframeFileName(key);
  if (fileName !== undefined && NON_PATTERN_BASENAMES.has(fileName)) {
    return false;
  }
  return !NON_PATTERN_PREFIXES.some((prefix) => key.startsWith(prefix));
}

/**
 * Whether a path under the patterns root is an iframe pattern's guest source:
 * browser code that `deno bundle` turns into the module the pattern hands its
 * `cf-iframe`, and that the pattern compiler never loads.
 */
export function isIframeGuestSource(
  path: string,
  patternsDir: string,
): boolean {
  const fileName = iframeFileName(patternKey(path, patternsDir));
  return fileName !== undefined && IFRAME_GUEST_BASENAMES.has(fileName);
}

/**
 * Whether a path under the patterns root is an iframe pattern's guest bundle:
 * the module `deno bundle` writes from its guest source, which the pattern
 * reads as a data file.
 */
export function isIframeGuestBundle(
  path: string,
  patternsDir: string,
): boolean {
  return iframeFileName(patternKey(path, patternsDir)) === "guest.js";
}

/** The file name of a pattern key that lies in an iframe pattern's tree. */
function iframeFileName(key: string): string | undefined {
  const segments = key.split("/");
  return segments.slice(0, -1).some((segment) => segment.startsWith("iframe-"))
    ? segments.at(-1)
    : undefined;
}

export async function collectPatternFiles(
  dir: string = PATTERNS_DIR,
): Promise<string[]> {
  if (
    normalizePatternPath(dir).split("/").includes("patterns-legacy") ||
    normalizePatternPath(dir).replace(/\/$/, "").split("/").at(-1) ===
      ROW_PATTERNS_DIR
  ) {
    return [];
  }
  const files: string[] = [];

  async function walk(current: string) {
    for await (const entry of Deno.readDir(current)) {
      const path = `${current}/${entry.name}`;
      if (entry.isDirectory) {
        await walk(path);
        continue;
      }
      if (!entry.isFile) continue;
      if (!isPatternSource(path, dir)) continue;
      files.push(path);
    }
  }

  await walk(dir);
  return files.sort();
}

/**
 * Every authored pattern source across all registered source trees, relative
 * to `repoRoot`. Collected against that root rather than the process's own
 * directory, since a test runs from wherever its package does.
 */
export async function collectAllPatternFiles(
  repoRoot: string,
): Promise<string[]> {
  const found = await Promise.all(
    PATTERN_TREES.map((tree) =>
      collectPatternFiles(join(repoRoot, tree.directory))
    ),
  );
  return found.flat()
    .map((file) => normalizePatternPath(relative(repoRoot, file)))
    .sort();
}

/** Returns the compiled-row entries and their modules relative to `repoRoot`. */
export async function collectRowPatternFiles(
  repoRoot: string,
): Promise<string[]> {
  const files: string[] = [];
  for await (
    const entry of walk(join(repoRoot, ROW_PATTERNS_DIR), {
      includeDirs: false,
      exts: [".ts", ".tsx"],
    })
  ) {
    if (!entry.isFile || /\.test\.tsx?$/.test(entry.name)) continue;
    files.push(normalizePatternPath(relative(repoRoot, entry.path)));
  }
  return files.sort();
}

/**
 * Every pattern key that has a baseline directory, including retired ones.
 *
 * A pattern's own directory is named for its file (`home.tsx`), so a name
 * ending in `.ts`/`.tsx` terminates the walk and anything else is an
 * intermediate path segment (`system/`). That is the only thing distinguishing
 * the two — baselines live at `<dir>/<pattern path>/<file>.json`, and a pattern
 * path is exactly the route suffix the updater keys on.
 */
export async function collectBaselineKeys(
  baselinesDir: string,
): Promise<string[]> {
  const keys: string[] = [];
  async function walk(current: string, prefix: string) {
    let entries: Deno.DirEntry[];
    try {
      entries = [...Deno.readDirSync(current)];
    } catch (error) {
      if (error instanceof Deno.errors.NotFound) return;
      throw error;
    }
    for (const entry of entries) {
      if (!entry.isDirectory) continue;
      const key = prefix ? `${prefix}/${entry.name}` : entry.name;
      if (entry.name.endsWith(".ts") || entry.name.endsWith(".tsx")) {
        keys.push(key);
      } else {
        await walk(`${current}/${entry.name}`, key);
      }
    }
  }
  await walk(baselinesDir, "");
  return keys.sort();
}

/**
 * The keys baselines are recorded under, grouped by the key each one's pattern
 * has now (`currentKey`, the runtime's table of moves by default). A baseline
 * directory is named for the key its pattern had when the baseline was
 * recorded and never moves, so a pattern that moved has baselines under each
 * key it had.
 */
export async function baselineKeysByPattern(
  baselinesDir: string,
  currentKey: (key: string) => string = currentPatternKey,
): Promise<Map<string, string[]>> {
  const byPattern = new Map<string, string[]>();
  for (const key of await collectBaselineKeys(baselinesDir)) {
    const current = currentKey(key);
    const keys = byPattern.get(current);
    if (keys === undefined) byPattern.set(current, [key]);
    else keys.push(key);
  }
  return byPattern;
}

/**
 * Every pattern the update compatibility gate judges, as repository-relative
 * paths: each of `files`, then the path of each pattern whose file is gone but
 * which still has baselines under `baselinesDir` or is one of the
 * `acceptedBreakPatterns`, the keys the accepted contract breaks name.
 *
 * A gone pattern is judged like any other, by whichever run is given its path,
 * so no run has to ask about the tree as a whole. The gate and the lanes that
 * divide it both build their lists here, so the two agree.
 *
 * A pattern that moved is judged once, under the key it has now
 * (`baselineKeysByPattern`), with the baselines recorded under every key it
 * had. An accepted break names the key a pattern has now, so one naming a key
 * the pattern moved from is reported as orphaned.
 */
export async function collectCompatibilityPaths(
  files: readonly string[],
  baselinesDir: string,
  acceptedBreakPatterns: readonly string[],
  currentKey: (key: string) => string = currentPatternKey,
): Promise<string[]> {
  const present = new Set(files.map((file) => patternKey(file)));
  const recorded = await baselineKeysByPattern(baselinesDir, currentKey);
  const gone = new Set(
    [...recorded.keys(), ...acceptedBreakPatterns].filter((key) =>
      !present.has(key)
    ),
  );
  return [...files, ...[...gone].map((key) => patternPath(key))];
}
