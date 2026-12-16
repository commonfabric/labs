/**
 * Private versions keep a pattern's data files on the person's machine.
 *
 * A version of a person's own pattern is sent to the index with each of its
 * data files that may hold what they keep there (a `data` or `media` file,
 * by `dataFileKind`: records, notes, photos) as its name and SHA-256 only.
 * The bytes go into a content-addressed store on this machine, which restores
 * them when a version is read back here. Only sharing a version sends them,
 * inside the share request, to the public record alone. Code, including the
 * HTML, CSS and JS an interface is written in, is sent as before.
 *
 * The pattern's id is unchanged: it is computed over the whole program before
 * anything is withheld, and the index never recomputes it.
 * `docs/specs/pattern-index-private-data-files.md` has the design.
 */

import { encodeHex } from "@std/encoding/hex";
import { sha256 } from "@commonfabric/content-hash";
import { dataFileKind } from "@commonfabric/text/data-file";
import type {
  PatternIndexProgram,
  PatternIndexProgramFile,
  PatternIndexWithheldFile,
} from "./client.ts";

/** Where withheld contents are kept, and read back from, by their hash. */
export interface PatternIndexDataFileStore {
  keepDataFile(sha256: string, contents: string): Promise<void>;

  /** The contents kept under `sha256`, or `undefined` when none are. */
  readDataFile(sha256: string): Promise<string | undefined>;
}

/** Whether a data file named `name` is withheld from a private version. */
export const isWithheldDataFile = (name: string): boolean =>
  dataFileKind(name) !== "interface";

/**
 * The SHA-256, in lowercase hex, of the UTF-8 encoding of `contents`: what a
 * withheld entry names a data file's contents by.
 */
export const dataFileSha256 = (contents: string): string =>
  encodeHex(sha256(new TextEncoder().encode(contents)));

/**
 * The data files of `program` a private version withholds, with their
 * contents: what a share of it sends.
 */
export const withheldDataFiles = (
  program: PatternIndexProgram,
): PatternIndexProgramFile[] => {
  const data = new Set(program.dataFiles ?? []);
  return program.files.flatMap((file) =>
    "contents" in file && data.has(file.name) &&
      file.name !== program.main && isWithheldDataFile(file.name)
      ? [{ name: file.name, contents: file.contents }]
      : []
  );
};

/**
 * `program` as a private version sends it, with each file
 * {@link withheldDataFiles} names withheld, after keeping its contents in
 * `store`.
 */
export const withholdDataFiles = async (
  program: PatternIndexProgram,
  store: PatternIndexDataFileStore,
): Promise<PatternIndexProgram> => {
  const withheld = new Map<string, string>();
  for (const file of withheldDataFiles(program)) {
    const hash = dataFileSha256(file.contents);
    await store.keepDataFile(hash, file.contents);
    withheld.set(file.name, hash);
  }
  if (withheld.size === 0) return program;
  return {
    ...program,
    files: program.files.map((file) => {
      const hash = withheld.get(file.name);
      return hash === undefined ? file : { name: file.name, sha256: hash };
    }),
  };
};

/**
 * `program` with the contents of each withheld file `store` holds put back.
 * A file whose contents are not kept here stays withheld.
 */
export const restoreDataFiles = async (
  program: PatternIndexProgram,
  store: PatternIndexDataFileStore,
): Promise<PatternIndexProgram> => {
  if (program.files.every((file) => "contents" in file)) return program;
  const files: (PatternIndexProgramFile | PatternIndexWithheldFile)[] = [];
  for (const file of program.files) {
    const contents = "contents" in file
      ? undefined
      : await store.readDataFile(file.sha256);
    files.push(contents === undefined ? file : { name: file.name, contents });
  }
  return { ...program, files };
};

/** The names of `program`'s files that are still withheld. */
export const stillWithheld = (
  program: Pick<PatternIndexProgram, "files">,
): string[] =>
  program.files.flatMap((file) => "contents" in file ? [] : [file.name]);

/** A program every file of which carries its contents. */
export interface PatternIndexCompleteProgram
  extends Omit<PatternIndexProgram, "files"> {
  files: readonly PatternIndexProgramFile[];
}

/**
 * A program read back whose data files were kept on the machine that made
 * the version, and are not on this one.
 */
export class WithheldDataFilesError extends Error {
  override name = "WithheldDataFilesError";
  readonly files: readonly string[];

  constructor(files: readonly string[]) {
    super(
      `${files.join(", ")} ${
        files.length === 1 ? "was" : "were"
      } kept only on the machine that made this version, and ${
        files.length === 1 ? "is" : "are"
      } not on this one`,
    );
    this.files = files;
  }
}

/**
 * `program`, when every file carries its contents.
 *
 * @throws WithheldDataFilesError naming the files that do not.
 */
export const completeProgram = (
  program: PatternIndexProgram,
): PatternIndexCompleteProgram => {
  const files: PatternIndexProgramFile[] = [];
  const missing: string[] = [];
  for (const file of program.files) {
    if ("contents" in file) files.push(file);
    else missing.push(file.name);
  }
  if (missing.length > 0) throw new WithheldDataFilesError(missing);
  return { ...program, files };
};
