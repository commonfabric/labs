/**
 * Checks compiled-row authoring types and category boundaries, then compiles
 * each entry with the native compiler. Its emission path checks flows and
 * verifies every plan with its imports before publishing the manifest.
 */

import { exists } from "@std/fs/exists";
import { dirname, join } from "@std/path";
import * as posix from "@std/path/posix";

import ts from "typescript";

import { PATTERN_CATEGORIES, ROW_PATTERNS_DIR } from "./package-layout.ts";
import { collectRowPatternFiles, REPO_ROOT } from "./pattern-files.ts";
import { checkRowTypes } from "./typecheck.ts";

/** Returns the position of a repository-relative row source in the layout. */
function category(file: string): number {
  const [root, name] = file.split("/");
  const index = PATTERN_CATEGORIES.findIndex((value) => value === name);
  if (root !== ROW_PATTERNS_DIR || index < 0) {
    throw new Error(`Unknown pattern category in ${file}`);
  }
  return index;
}

/** Reads static imports and re-exports, including type-only dependencies. */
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
    if (!spec.text.startsWith("./") && !spec.text.startsWith("../")) {
      throw new Error(`${file} imports an external module ${spec.text}`);
    }
    const target = posix.join(posix.dirname(file), spec.text);
    if (category(target) > from) {
      throw new Error(`${file} imports a later category through ${spec.text}`);
    }
    imports.push({ target, start: spec.getStart(source), end: spec.end });
  }
  return imports;
}

/** Compiles a root and its linked plans with the core's pinned toolchain. */
async function compile(
  file: string,
  entry: string,
  out: string,
  lock: string,
): Promise<number> {
  const bin = Deno.env.get("CF_TEST_BIN_DIR");
  const args = [
    ...bin ? [] : [
      "run",
      "--quiet",
      "--locked",
      "-p",
      "commonfabric-core-compiler",
      "--bin",
      "commonfabric-compiler",
      "--",
    ],
    "--compile",
    entry,
    "--out-dir",
    out,
  ];
  if (await exists(lock)) args.push("--check-lock", lock);
  const result = await new Deno.Command(
    bin ? join(bin, "commonfabric-compiler") : "cargo",
    {
      cwd: join(REPO_ROOT, "runtime/core"),
      env: {
        CARGO_TARGET_DIR: Deno.env.get("CARGO_TARGET_DIR") ??
          join(REPO_ROOT, ".ci-cache/build/row-patterns"),
      },
      args,
    },
  ).output();
  if (!result.success) {
    throw new Error(
      `Compilation failed for ${file}\n${
        new TextDecoder().decode(result.stderr)
      }`,
    );
  }
  const manifest: { links: unknown[] } = JSON.parse(
    await Deno.readTextFile(join(out, "manifest.json")),
  );
  return manifest.links.length + 1;
}

/** Gives the native CLI one directory containing the complete import graph. */
async function bundleEntry(
  root: string,
  file: string,
  bundle: Set<string>,
  imports: ReturnType<typeof rowImports>,
  temp: string,
) {
  const dir = posix.dirname(file);
  const original = join(root, file);
  if (Array.from(bundle).every((path) => path.startsWith(dir + "/"))) {
    return original;
  }
  // The CLI bounds imports at the entry's directory. For a shared
  // dependency, place the entry at the bundle root and rebase just its
  // import literals. The imported modules retain their relative paths.
  const stage = await Deno.makeTempDir({ dir: temp });
  for (const path of bundle) {
    const dest = join(stage, path);
    await Deno.mkdir(dirname(dest), { recursive: true });
    await Deno.copyFile(join(root, path), dest);
  }
  let text = await Deno.readTextFile(original);
  for (const { target, start, end } of imports.toReversed()) {
    text = text.slice(0, start) + JSON.stringify("./" + target) +
      text.slice(end);
  }
  const entry = join(stage, posix.basename(file));
  await Deno.writeTextFile(entry, text);
  return entry;
}

/**
 * Checks every source as an entry or a transitive dependency. A named main
 * remains an entry even when another pattern also imports it.
 */
export async function checkRowPatterns(root = REPO_ROOT): Promise<string[]> {
  const files = await collectRowPatternFiles(root);
  if (!files.length) throw new Error("No compiled-row sources found");
  const modules = new Map<string, ReturnType<typeof rowImports>>();
  const sources = new Set(files);
  const roots = new Set(files);
  for (const file of files) {
    const imports = rowImports(
      file,
      await Deno.readTextFile(join(root, file)),
    );
    modules.set(file, imports);
    for (const { target } of imports) {
      if (!sources.has(target)) {
        throw new Error(`${file} imports missing source ${target}`);
      }
      if (!/\/main\.tsx?$/.test(target)) roots.delete(target);
    }
  }
  const checked = await checkRowTypes(REPO_ROOT, [
    join(root, ROW_PATTERNS_DIR),
  ]);
  if (!checked.success) {
    throw new Error(new TextDecoder().decode(checked.stderr));
  }

  const temp = await Deno.makeTempDir({ prefix: "row-patterns-" });
  const covered = new Set<string>();
  try {
    for (const file of roots) {
      const bundle = new Set([file]);
      for (const path of bundle) {
        covered.add(path);
        for (const { target } of modules.get(path)!) bundle.add(target);
      }
      const entry = await bundleEntry(
        root,
        file,
        bundle,
        modules.get(file)!,
        temp,
      );
      const plans = await compile(
        file,
        entry,
        join(temp, file),
        join(root, posix.dirname(file), "root.lock"),
      );
      console.log(
        `Verified ${file} (${plans} ${plans === 1 ? "plan" : "plans"})`,
      );
    }
    for (const file of files) {
      if (!covered.has(file)) throw new Error(`No entry reaches ${file}`);
    }
    return [...roots];
  } finally {
    await Deno.remove(temp, { recursive: true });
  }
}

if (import.meta.main) {
  const entries = await checkRowPatterns();
  console.log(`Checked ${entries.length} compiled-row entries.`);
}
