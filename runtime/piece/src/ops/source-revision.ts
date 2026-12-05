/**
 * The program a revision of a piece's source writes, assembled from the
 * source the piece holds and the files a caller changes.
 *
 * A revision is the piece's current source tree with the changed files
 * written into it, assembled from its entry by `harness.resolve` — the
 * operation that assembles a program from any source of truth, and the one
 * `cf piece setsrc` runs over a directory. So revising a piece in place is the
 * same operation as `cf piece getsrc` into a directory, editing some files,
 * and `setsrc` of its entry: a file the caller does not change stays as it is,
 * a module nothing imports any more is not part of the program, and a data
 * file the source reads is attached because the source reads it.
 *
 * The one file `setsrc` has to be told about is a data file the source cannot
 * name, read by a computed path or shipped without being read; `getsrc` warns
 * about those and `setsrc` takes each as a `--datafile`. A revision here
 * carries each such file of the current source over itself, since its tree is
 * the current source and nothing else records them.
 *
 * A binary media file is the other exception. A person running `setsrc` has
 * its bytes on disk, but the caller of a revision has none: the source holds
 * it as a `data:` URL that is never shown, and a revision cannot write one. So
 * a revision neither writes nor drops one, and each is carried over as the
 * source holds it, read or not.
 */

import { InMemoryProgram } from "@commonfabric/js-compiler/program";
import type { Runtime, RuntimeProgram } from "@commonfabric/runner";
import { isStoredAsDataUrl } from "@commonfabric/text/data-file";
import type { PieceSourceState } from "./piece-origin.ts";

/** One file a revision writes: its name in the source and its new contents. */
export interface PieceSourceFileChange {
  name: string;
  contents: string;
}

/** The program {@link revisedPieceSourceProgram} assembled. */
export interface RevisedPieceSource {
  /** The program to apply, running the export the piece runs now. */
  program: RuntimeProgram;

  /**
   * Files of the current source that are not in `program`, because nothing
   * the revised entry reaches imports or reads them any more. Sorted.
   */
  dropped: string[];
}

/**
 * Assembles the program a revision writes: `current`, the piece's source
 * state, with `changes` written into its files, resolved from its entry and
 * its source roots.
 *
 * Throws, naming the file, for a change no source could list: a name that is
 * not grounded and normalized (`/lib/util.ts`, never `lib/util.ts` or
 * `/a/../util.ts`), a name given twice, or a binary media file, which is
 * stored as a `data:` URL and kept as the source holds it. Throws as well for
 * a changed file the revised program does not contain, since writing it
 * changes nothing and the change was almost certainly meant to; and for a
 * tree the resolver cannot assemble, such as an import of a file it lacks.
 */
export async function revisedPieceSourceProgram(
  runtime: Runtime,
  current: Pick<
    PieceSourceState,
    "entry" | "files" | "dataFiles" | "sourceRoots" | "pattern"
  >,
  changes: readonly PieceSourceFileChange[],
): Promise<RevisedPieceSource> {
  const entry = current.entry;
  if (entry === undefined || current.files.length === 0) {
    throw new Error("the piece holds no authored source to revise");
  }
  const base = new Map(current.files.map((file) => [file.name, file.contents]));
  const tree = new Map(base);
  const changed = new Set<string>();
  for (const change of changes) {
    assertSourceFileName(change.name);
    if (changed.has(change.name)) {
      throw new Error(`"${change.name}" is changed more than once`);
    }
    if (isStoredAsDataUrl(change.name)) {
      throw new Error(
        `"${change.name}" is a binary media file, which a revision keeps as ` +
          `the source holds it and cannot write`,
      );
    }
    changed.add(change.name);
    tree.set(change.name, change.contents);
  }

  const sourceRoots = current.sourceRoots ?? [];
  const resolve = (files: ReadonlyMap<string, string>) =>
    runtime.harness.resolve(
      new InMemoryProgram(entry, Object.fromEntries(files)),
      { sourceRoots },
    );

  const carried = await carriedDataFiles(current, () => resolve(base));

  const revised = await resolve(tree);
  const files = [...revised.files];
  const dataFiles = [...(revised.dataFiles ?? [])];
  const present = new Set(files.map((file) => file.name));
  for (const name of carried) {
    if (present.has(name)) continue;
    files.push({ name, contents: tree.get(name)! });
    dataFiles.push(name);
    present.add(name);
  }

  const unreached = [...changed].filter((name) => !present.has(name));
  if (unreached.length > 0) {
    throw new Error(
      `${
        unreached.map((name) => `"${name}"`).join(", ")
      } would not be part of the revised program: nothing the entry ` +
        `"${entry}" reaches imports it or reads it as data. Import it from ` +
        `a module the entry reaches, or correct the name to the file you ` +
        `meant to change.`,
    );
  }

  return {
    program: {
      ...revised,
      files,
      ...(dataFiles.length === 0 ? {} : { dataFiles }),
      ...(current.pattern === undefined
        ? {}
        : { mainExport: current.pattern.symbol }),
    },
    dropped: current.files
      .map((file) => file.name)
      .filter((name) => !present.has(name))
      .sort(),
  };
}

/**
 * The data files of `current` a revision carries over whether or not its
 * source reads them: each one the source cannot name, which resolving the
 * current tree again does not attach, and each binary media file.
 *
 * A current tree that no longer resolves — one stored before a rule it now
 * breaks — cannot say which files it names, and refusing would refuse the
 * revision that repairs it, so then every data file is carried.
 */
async function carriedDataFiles(
  current: Pick<PieceSourceState, "files" | "dataFiles">,
  resolveCurrent: () => Promise<RuntimeProgram>,
): Promise<string[]> {
  const data = new Set(current.dataFiles);
  for (const file of current.files) {
    if (isStoredAsDataUrl(file.name)) data.add(file.name);
  }
  if (data.size === 0) return [];
  let declared: ReadonlySet<string>;
  try {
    declared = new Set((await resolveCurrent()).dataFiles ?? []);
  } catch {
    return [...data];
  }
  return [...data].filter((name) =>
    !declared.has(name) || isStoredAsDataUrl(name)
  );
}

/**
 * Throws, naming it, for a file name that is not the grounded, normalized form
 * a source lists its files by: `/` and then segments, none of them empty,
 * `.`, or `..`.
 */
export function assertSourceFileName(name: string): void {
  const segments = name.split("/");
  if (
    segments[0] !== "" || segments.length < 2 ||
    segments.slice(1).some((segment) =>
      segment === "" || segment === "." || segment === ".."
    )
  ) {
    throw new Error(
      `"${name}" is not a source file name: name each file as the source ` +
        `lists it, starting with "/" and with no "." or ".." segments`,
    );
  }
}
