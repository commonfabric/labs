/** Compiled row sources and the keys used by historical compatibility records. */

import { exists } from "@std/fs/exists";
import { walk } from "@std/fs/walk";
import { dirname } from "@std/path/dirname";
import { fromFileUrl } from "@std/path/from-file-url";
import { join } from "@std/path/join";
import { relative } from "@std/path/relative";

import { ROW_PATTERNS_DIR } from "./package-layout.ts";

/** The repository root, absolute, whatever directory a task was started in. */
export const REPO_ROOT = fromFileUrl(new URL("..", import.meta.url)).replace(
  /\/$/,
  "",
);

export const PATTERNS_DIR = "patterns";

/** A source tree whose authored modules are checked as patterns. */
export interface PatternTree {
  /** Repository-relative directory containing the source modules. */
  readonly directory: string;

  /** Baseline-key prefix when the source tree is outside `PATTERNS_DIR`. */
  readonly keyPrefix?: string;

  /** Program root allowed to resolve the tree's local imports. */
  readonly programRoot?: string;
}

/** No Cell source trees participate in pattern compatibility checks. */
export const PATTERN_TREES: readonly PatternTree[] = [];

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
 * root, e.g. `system/home/main.tsx`.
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

/**
 * Separates native sources and scenarios from browser files and other assets.
 * A guest's contract belongs to both compilers. Paths are repository-relative.
 */
export async function collectRowFiles(repoRoot: string) {
  const sources: string[] = [];
  const tests: string[] = [];
  const assets: string[] = [];
  for await (
    const entry of walk(join(repoRoot, ROW_PATTERNS_DIR), {
      includeDirs: false,
    })
  ) {
    if (!entry.isFile) continue;
    const file = normalizePatternPath(relative(repoRoot, entry.path));
    if (!/\.tsx?$/.test(file) || file.endsWith(".d.ts")) {
      assets.push(file);
    } else if (/\.test\.tsx?$/.test(file)) {
      tests.push(file);
    } else {
      if (
        NON_PATTERN_BASENAMES.has(entry.name) &&
        await exists(join(dirname(entry.path), "guest.js"), { isFile: true })
      ) {
        assets.push(file);
        if (IFRAME_GUEST_BASENAMES.has(entry.name)) continue;
      }
      sources.push(file);
    }
  }
  return {
    sources: sources.sort(),
    tests: tests.sort(),
    assets: assets.sort(),
  };
}
