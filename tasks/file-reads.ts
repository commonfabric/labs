/**
 * Which modules open a file by its path, as their string literals name it: a
 * fixture, a table of test vectors, or a source that a test reads as text.
 */

import { existsSync } from "@std/fs";
import * as path from "@std/path";
import ts from "typescript";
import { isTestModule } from "./typecheck.ts";

/** A literal that can be a path, or one part of a path. */
const PART = /^[\w@.+-]+(\/[\w@.+-]*)*$/;

/** The files that make a directory a package, or a workspace of packages. */
const MANIFESTS = ["deno.json", "deno.jsonc", "Cargo.toml", "package.json"];

/** A directory for what is written for tests alone. */
const FOR_TESTS = /(^|\/)tests?\//;

/** What a module's literals say of paths. */
interface Named {
  /** The literals that can be paths, each in its shortest form. */
  parts: ReadonlySet<string>;

  /** The directories a literal can start from. */
  starts: readonly string[];
}

/**
 * The text of each string literal of `source`, and of each template up to its
 * first placeholder, or up to its second where it begins with one.
 */
function literalsIn(module: string, source: string): string[] {
  const literals: string[] = [];
  const visit = (node: ts.Node) => {
    if (ts.isStringLiteralLike(node)) {
      literals.push(node.text);
    } else if (ts.isTemplateExpression(node)) {
      literals.push(node.head.text || node.templateSpans[0]!.literal.text);
    }
    ts.forEachChild(node, visit);
  };
  visit(ts.createSourceFile(module, source, ts.ScriptTarget.Latest));
  return literals;
}

/** Helper for `fileReaders()`, which reads the literals of one module. */
function namedIn(module: string, source: string): Named {
  const parts = new Set<string>();
  const own = path.dirname(module);
  const starts = new Set([own, "."]);
  let above = own;
  for (const literal of literalsIn(module, source)) {
    // A slash comes first where the literal follows a directory's name.
    const text = literal.replace(/^\//, "");
    if (!PART.test(text)) continue;
    const part = path.normalize(text).replace(/\/$/, "");
    if (/^\.\.?(\/\.\.)*$/.test(part)) {
      // A literal that only climbs, such as `../..`, gives another start, and
      // each `..` after another one can climb from there.
      starts.add(path.join(own, part));
      above = path.join(above, part);
      starts.add(above);
    } else {
      parts.add(part);
    }
  }
  return { parts, starts: [...starts] };
}

/**
 * Returns a function giving the modules among `modules` that name a file, by
 * repository-relative paths on both sides in the tree at `root`. Each module is
 * read once, the first time it is asked about.
 *
 * A module names a file if one of its literals, or several of them together,
 * lead to it from the module's directory or from the root, as `new URL()` and
 * `path.join()` put them together. Where the literals are in the module does
 * not count. In a module for tests, a literal that leads to a directory names
 * every file below it, unless the directory holds the module itself, is a
 * package, or is at the repository's root, each too wide to say what is read. A
 * module that builds a path from something other than literals, such as a list
 * of names that it read, is not found.
 */
export function fileReaders(
  root: string,
): (file: string, modules: Iterable<string>) => string[] {
  const read = new Map<string, Named>();
  const namedBy = (module: string): Named => {
    let known = read.get(module);
    if (known === undefined) {
      const file = path.join(root, module);
      // A change can delete a module that others still import.
      const source = existsSync(file) ? Deno.readTextFileSync(file) : "";
      known = namedIn(module, source);
      read.set(module, known);
    }
    return known;
  };
  const packages = new Map<string, boolean>();
  const isPackage = (directory: string): boolean => {
    let known = packages.get(directory);
    if (known === undefined) {
      known = MANIFESTS.some((name) =>
        existsSync(path.join(root, directory, name))
      );
      packages.set(directory, known);
    }
    return known;
  };
  return (file, modules) => {
    // The file and the directories around it, each with whether naming it
    // names the file.
    const around: { at: string; names: boolean }[] = [];
    for (let at = file; at !== "."; at = path.dirname(at)) {
      const names = at === file || at.includes("/") && !isPackage(at);
      around.push({ at, names });
    }
    const literalsFrom = new Map<string, string[]>();
    const names = (module: string): boolean => {
      const forTests = isTestModule(module) || FOR_TESTS.test(module);
      const { parts, starts } = namedBy(module);
      const reached = new Set(starts);
      for (const from of reached) {
        let literals = literalsFrom.get(from);
        if (literals === undefined) {
          literals = around.map(({ at }) =>
            path.relative(`/${from}`, `/${at}`)
          );
          literalsFrom.set(from, literals);
        }
        for (const [i, { at, names }] of around.entries()) {
          if (!parts.has(literals[i]!) || reached.has(at)) continue;
          if (
            names && (forTests || at === file) && !module.startsWith(`${at}/`)
          ) {
            return true;
          }
          reached.add(at);
        }
      }
      return false;
    };
    return [...modules].filter((module) => module !== file && names(module));
  };
}
