/**
 * Checks category boundaries and compiles entries and scenarios with Rust.
 * The compiler checks flows and verifies every plan with its imports
 * before publishing the manifest. `--out DIR` keeps the compiled plans.
 */

import { parseArgs } from "@std/cli/parse-args";
import { exists } from "@std/fs/exists";
import { join, resolve } from "@std/path";
import * as posix from "@std/path/posix";

import ts from "typescript";

import { PATTERN_CATEGORIES, ROW_PATTERNS_DIR } from "./package-layout.ts";
import { collectRowFiles, REPO_ROOT } from "./pattern-files.ts";

/** Returns the position of a repository-relative row source in the layout. */
function category(file: string): number {
  const [root, name] = file.split("/");
  const index = PATTERN_CATEGORIES.findIndex((value) => value === name);
  if (root !== ROW_PATTERNS_DIR || index < 0) {
    throw new Error(`Unknown pattern category in ${file}`);
  }
  return index;
}

/** Reads static imports and re-exports without type-checking the module. */
export function rowImports(file: string, text: string) {
  const from = category(file);
  const source = ts.createSourceFile(file, text, ts.ScriptTarget.Latest);
  const imports = [];
  for (const statement of source.statements) {
    if (
      !ts.isImportDeclaration(statement) && !ts.isExportDeclaration(statement)
    ) {
      continue;
    }
    const spec = statement.moduleSpecifier;
    if (!spec || !ts.isStringLiteral(spec)) continue;
    if (spec.text === "@commonfabric/pattern-language") continue;
    if (
      /\.test\.tsx?$/.test(file) &&
      spec.text === "@commonfabric/pattern-language/test"
    ) continue;
    if (!spec.text.startsWith("./") && !spec.text.startsWith("../")) {
      throw new Error(`${file} imports an external module ${spec.text}`);
    }
    const target = posix.join(posix.dirname(file), spec.text);
    if (category(target) > from) {
      throw new Error(`${file} imports a later category through ${spec.text}`);
    }
    imports.push(target);
  }
  return imports;
}

/** Uses the native workflow's compiler or builds it with the pinned toolchain. */
export async function compilerPath(): Promise<string> {
  const bin = Deno.env.get("CF_TEST_BIN_DIR");
  if (bin) return join(bin, "commonfabric-compiler");
  const target = Deno.env.get("CARGO_TARGET_DIR") ??
    join(REPO_ROOT, "runtime/core/target");
  return await buildCompiler(REPO_ROOT, target);
}

/** Builds the compiler of the checkout at `root` into `target`. */
export async function buildCompiler(
  root: string,
  target: string,
): Promise<string> {
  const cwd = join(root, "runtime/core");
  const result = await new Deno.Command("cargo", {
    cwd,
    env: { CARGO_TARGET_DIR: target },
    args: [
      "build",
      "--quiet",
      "--locked",
      "--workspace",
      "--bin",
      "commonfabric-compiler",
    ],
  }).output();
  if (!result.success) throw new Error(new TextDecoder().decode(result.stderr));
  return join(resolve(cwd, target), "debug", "commonfabric-compiler");
}

/** Reports native diagnostics with the repository path of the entry. */
async function compile(compiler: string, file: string, args: string[]) {
  const result = await new Deno.Command(compiler, { args }).output();
  if (!result.success) {
    throw new Error(
      `Compilation failed for ${file}\n${
        new TextDecoder().decode(result.stderr)
      }`,
    );
  }
  if (result.stderr.length) {
    console.error(new TextDecoder().decode(result.stderr).trimEnd());
  }
  return new TextDecoder().decode(result.stdout).trim();
}

/** An entry of the pattern tree and how the compiler is called for it. */
export interface RowEntry {
  /** The repository-relative path of the entry. */
  file: string;

  /** The arguments that select the entry and its source root. */
  args: string[];

  /** The path of the lineage lock beside the entry, if there is one. */
  lock?: string;
}

/**
 * Lists the entries of the pattern tree at `root`, and its test files. Every
 * source is an entry or a transitive dependency of one. A named main remains
 * an entry even when another pattern also imports it.
 */
export async function rowEntries(
  root: string,
): Promise<{ entries: RowEntry[]; tests: string[] }> {
  const { sources: files, tests } = await collectRowFiles(root);
  if (!files.length) throw new Error("No compiled-row sources found");
  const modules = new Map<string, string[]>();
  const sources = new Set(files);
  const roots = new Set(files);
  for (const file of [...files, ...tests]) {
    const imports = rowImports(
      file,
      await Deno.readTextFile(join(root, file)),
    );
    const source = sources.has(file);
    if (source) modules.set(file, imports);
    for (const target of imports) {
      if (!sources.has(target)) {
        throw new Error(`${file} imports missing source ${target}`);
      }
      // A test importing an entry must not remove its plan and lock checks.
      if (source && !/\/main\.tsx?$/.test(target)) roots.delete(target);
    }
  }

  const covered = new Set<string>();
  const entries: RowEntry[] = [];
  for (const file of roots) {
    const bundle = new Set([file]);
    const dir = posix.dirname(file);
    let shared = false;
    for (const path of bundle) {
      covered.add(path);
      if (!path.startsWith(dir + "/")) shared = true;
      for (const target of modules.get(path)!) bundle.add(target);
    }
    const entry: RowEntry = { file, args: ["--compile", join(root, file)] };
    // Preserve standalone source identities. A shared import needs a
    // common source root so Rust sees the original paths and entry text.
    if (shared) entry.args.push("--root", join(root, ROW_PATTERNS_DIR));
    const lock = join(root, dir, "root.lock");
    if (await exists(lock)) entry.lock = lock;
    entries.push(entry);
  }
  for (const file of files) {
    if (!covered.has(file)) throw new Error(`No entry reaches ${file}`);
  }
  return { entries, tests };
}

/**
 * Compiles every entry and scenario, and returns the entries. `keep` is a
 * directory for the compiled plans, with one directory for each entry. Without
 * it, they are deleted.
 */
export async function checkRowPatterns(
  root = REPO_ROOT,
  keep?: string,
): Promise<string[]> {
  const { entries, tests } = await rowEntries(root);
  const compiler = await compilerPath();
  const temp = await Deno.makeTempDir({ prefix: "row-patterns-" });
  const plans = keep ?? temp;
  try {
    for (const { file, args, lock } of entries) {
      const out = join(plans, file);
      const check = lock === undefined ? [] : ["--check-lock", lock];
      await compile(compiler, file, [...args, "--out-dir", out, ...check]);
      const manifest: { links: unknown[] } = JSON.parse(
        await Deno.readTextFile(join(out, "manifest.json")),
      );
      const count = manifest.links.length + 1;
      console.log(
        `Verified ${file} (${count} ${count === 1 ? "plan" : "plans"})`,
      );
    }
    if (tests.length) {
      const args = ["--check-tests", ...tests.map((file) => join(root, file))];
      console.log(await compile(compiler, "pattern tests", args));
    }
    return entries.map(({ file }) => file);
  } finally {
    await Deno.remove(temp, { recursive: true });
  }
}

/** Where to keep the plans, if the caller asks to keep them. */
export function planDirectory(args: string[]): string | undefined {
  const { out, _ } = parseArgs(args, {
    string: ["out"],
    unknown(arg) {
      throw new Error(`Unexpected argument ${arg}`);
    },
  });
  if (_.length) throw new Error(`Unexpected argument ${_[0]}`);
  if (out === "") throw new Error("--out needs a directory");
  return out && resolve(out);
}

if (import.meta.main) {
  const entries = await checkRowPatterns(REPO_ROOT, planDirectory(Deno.args));
  console.log(`Checked ${entries.length} compiled-row entries.`);
}
