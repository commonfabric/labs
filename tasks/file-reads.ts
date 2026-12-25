/**
 * Which modules open a file by its path, as their string literals name it: a
 * fixture, a table of test vectors, or a source that a test reads as text.
 */

import { existsSync } from "@std/fs";
import * as path from "@std/path";

/** A string literal, up to the first placeholder of a template. */
const LITERAL = /"([^"\\\n]*)"|'([^'\\\n]*)'|`([^`\\$]*)/g;

/** A literal that can be a path, or one part of a path. */
const PART = /^[\w@.+-]+(\/[\w@.+-]*)*$/;

/** The files that make a directory a package, or a workspace of packages. */
const MANIFESTS = ["deno.json", "deno.jsonc", "Cargo.toml", "package.json"];

/** What a module's literals say of paths. */
interface Named {
  /** The literals that can be paths, each in its shortest form. */
  parts: ReadonlySet<string>;

  /** The directories a literal can start from. */
  starts: readonly string[];
}

/** Helper for `fileReaders()`, which reads the literals of one module. */
function namedIn(module: string, source: string): Named {
  const parts = new Set<string>();
  const own = path.dirname(module);
  const starts = new Set([own, "."]);
  for (const [, double, single, template] of source.matchAll(LITERAL)) {
    const literal = double ?? single ?? template ?? "";
    if (!PART.test(literal)) continue;
    const part = path.normalize(literal).replace(/\/$/, "");
    // A literal that only climbs, such as `../..`, gives another start.
    if (/^\.\.?(\/\.\.)*$/.test(part)) starts.add(path.join(own, part));
    else parts.add(part);
  }
  return { parts, starts: [...starts] };
}

/**
 * Returns a function giving the modules among `modules` that name a file, by
 * repository-relative paths on both sides in the tree at `root`. Each module is
 * read once, the first time it is asked about.
 *
 * A module names a file if a literal, or several literals one after the other,
 * lead to it from the module's directory or from the root, as `new URL()` and
 * `path.join()` put them together. A literal that leads to a directory names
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
  return (file, modules) => {
    // The file and the directories around it, each with whether naming it
    // names the file.
    const around: { at: string; names: boolean }[] = [];
    for (let at = file; at !== "."; at = path.dirname(at)) {
      const names = at === file || at.includes("/") &&
          !MANIFESTS.some((name) => existsSync(path.join(root, at, name)));
      around.push({ at, names });
    }
    const literalsFrom = new Map<string, string[]>();
    const names = (module: string): boolean => {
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
          if (names && !module.startsWith(`${at}/`)) return true;
          reached.add(at);
        }
      }
      return false;
    };
    return [...modules].filter((module) => module !== file && names(module));
  };
}
