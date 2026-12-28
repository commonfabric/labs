/**
 * What the Rust sources of a Cargo workspace read and start outside their own
 * crate, as their string literals name it: a file given to `include_str!`, a
 * fixture that a test opens, or a program that a test builds.
 */

import * as path from "@std/path";
import { rustTokens } from "./modules.ts";
import type { CargoCrate, CargoTarget } from "./targets.ts";

/** What one source file names outside its crate. */
export interface SourceReads {
  /** Files, and directories with a slash at the end, repository-relative. */
  paths: readonly string[];

  /** The packages of the workspace whose programs or modules it builds. */
  packages: readonly string[];
}

/** What {@link sourceReads} reads. */
export interface SourceReadsOptions {
  root: string;

  /** The directory holding the workspace manifest, repository-relative. */
  workspace: string;

  crates: readonly CargoCrate[];
  targets: readonly CargoTarget[];

  /** The files of a change, repository-relative, with those it deletes. */
  changed?: ReadonlySet<string>;
}

/** A literal that can be a path: words, dots and slashes. */
const PATH = /^[\w@.+\/-]*[\w@.+-]\.\w+$|^[\w@.+\/-]*\/[\w@.+\/-]*$/;

/**
 * What each Rust file of the workspace's crates names outside its crate, by
 * the file's repository-relative path. A file that names nothing is absent. A
 * file outside every crate that a target is built from counts as one of that
 * target's crate.
 *
 * A literal names a path if something is there, or was there before `changed`
 * deleted it, from the file's directory, the crate's, the workspace's or the
 * repository's root, since a program can join it to any of them, or from a
 * directory outside the crate that another literal of the file names. A
 * placeholder and a slash that a literal begins with are dropped, and a literal
 * of `format!` ends at its next brace. A directory at the repository's root is
 * only such a start, being too wide to say what is read, and one holding the
 * crate itself says nothing. A literal names a package if it is the package's
 * name, or the name of one of its binaries after `"--bin"`. A path or name that
 * a program puts together in any other way is not found.
 *
 * @throws where a file cannot be read, or holds a literal or comment that is
 * not closed.
 */
export function sourceReads(
  options: SourceReadsOptions,
): Map<string, SourceReads> {
  const { root, workspace, crates, targets } = options;
  const deleted = new Map<string, "file" | "directory">();
  for (const file of options.changed ?? []) {
    deleted.set(file, "file");
    for (let at = path.dirname(file); at !== "."; at = path.dirname(at)) {
      deleted.set(at, "directory");
    }
  }
  const kinds = new Map<string, "file" | "directory" | undefined>();
  const kindOf = (file: string) => {
    if (!kinds.has(file)) {
      let kind: "file" | "directory" | undefined;
      try {
        const { isDirectory } = Deno.statSync(path.join(root, file));
        kind = isDirectory ? "directory" : "file";
      } catch {
        // Without a deleted file there, the literal is no path from here.
        kind = deleted.get(file);
      }
      kinds.set(file, kind);
    }
    return kinds.get(file);
  };
  const packages = new Set(crates.map((crate) => crate.package));
  const bins = new Map(
    targets.filter(({ kind }) => kind === "bin").map((target) =>
      [target.name, target.package] as const
    ),
  );
  const directories = new Set(crates.map(({ directory }) => directory));
  const reads = new Map<string, SourceReads>();

  const read = (file: string, crate: CargoCrate) => {
    const before = reads.get(file);
    const paths = new Set(before?.paths);
    const built = new Set<string>();
    const literals = new Set<string>();
    let last: string | undefined;
    for (
      const token of rustTokens(
        Deno.readTextFileSync(path.join(root, file)),
        file,
      )
    ) {
      if (token.kind !== "string") continue;
      const { value } = token;
      const program = last === "--bin" ? bins.get(value) : undefined;
      last = value;
      if (program !== undefined) built.add(program);
      if (packages.has(value)) built.add(value);
      const text = value.replace(/^\{[^{}]*\}/, "");
      const brace = text.indexOf("{");
      const literal =
        (brace === -1 ? text : text.slice(0, text.lastIndexOf("/", brace) + 1))
          .replace(/^\//, "");
      if (PATH.test(literal)) literals.add(literal);
    }
    // A directory found from one base is a base as well, for every literal.
    const bases = new Set([
      path.dirname(file),
      crate.directory,
      workspace,
      "",
    ]);
    for (const base of bases) {
      for (const literal of literals) {
        const named = path.join(base, literal).replace(/\/$/, "");
        const holdsCrate = `${crate.directory}/`.startsWith(`${named}/`);
        if (
          named.startsWith("..") || named === "." || holdsCrate ||
          named.startsWith(`${crate.directory}/`)
        ) {
          continue;
        }
        const kind = kindOf(named);
        if (kind === "file") {
          paths.add(named);
        } else if (kind === "directory") {
          bases.add(named);
          if (named.includes("/")) paths.add(`${named}/`);
        }
      }
    }
    built.delete(crate.package);
    if (paths.size + built.size > 0) {
      reads.set(file, {
        paths: [...paths],
        packages: [...built.union(new Set(before?.packages))],
      });
    }
  };

  const walk = (directory: string, crate: CargoCrate) => {
    for (const entry of Deno.readDirSync(path.join(root, directory))) {
      const at = `${directory}/${entry.name}`;
      // A crate inside this one has sources of its own, and `target` holds
      // what Cargo built.
      if (
        entry.isDirectory && entry.name !== "target" && !directories.has(at)
      ) {
        walk(at, crate);
      } else if (entry.isFile && at.endsWith(".rs")) read(at, crate);
    }
  };
  for (const crate of crates) {
    walk(crate.directory, crate);
    const own = targets.filter((target) => target.package === crate.package);
    for (const file of new Set(own.flatMap(({ sources }) => sources))) {
      if (![...directories].some((at) => file.startsWith(`${at}/`))) {
        read(file, crate);
      }
    }
  }
  return reads;
}
