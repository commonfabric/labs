/**
 * `cf pattern history` and `cf pattern rollback`: the private versions the
 * index keeps of a person's patterns (see `pattern-versions.ts`), read back
 * and restored. History is the owner's alone; nobody else, admins included,
 * can list it.
 *
 * Rollback puts an old version back in two places: the files on disk, which
 * the person edits next, and the index, where it becomes the lineage's
 * newest version. Unless told `force`, it refuses to write over edits no
 * version keeps, since nothing could bring those back.
 */

import {
  dirname,
  join,
  normalize,
  relative,
  resolve,
  SEPARATOR,
} from "@std/path";
import {
  type PatternIndexClient,
  PatternIndexError,
  type PatternIndexLineage,
  type PatternIndexLink,
  type PatternIndexProgramFile,
  type PatternIndexPublishResponse,
  type PatternIndexVersionSummary,
  type PatternIndexWithheldFile,
} from "@commonfabric/pattern-index/client";
import { dataFileSha256 } from "@commonfabric/pattern-index/data-files";
import { keepPrivateFor } from "@commonfabric/pattern-index/privacy";
import { decodeDataFile, encodeDataFile } from "@commonfabric/text/data-file";
import { lineageForEntry, type SlotSources } from "./pattern-versions.ts";
import { shellWord } from "./shell-quote.ts";

/** A refusal phrased for the person, with nothing written. */
export class PatternHistoryError extends Error {
  override name = "PatternHistoryError";
}

/** One version as `cf pattern history` reports it. */
export interface HistoryRow {
  seq: number;
  versionId: string;
  createdAt: string;
  visibility: PatternIndexVersionSummary["visibility"];
  share: PatternIndexVersionSummary["share"];
  current: boolean;

  /** The version number whose source a rollback restored. */
  rolledBackFrom?: number;

  /** Its source's shared version number, and whether that is stable. */
  shared?: { number: number; stable: boolean };
}

/** The versions kept for `entry`, newest first. */
export async function entryHistory(
  client: Pick<PatternIndexClient, "listLineages" | "listVersions">,
  entry: string,
  sources: SlotSources,
): Promise<{ lineage: PatternIndexLineage; rows: HistoryRow[] }> {
  const lineage = await requireLineage(client, entry, sources);
  const { versions } = await client.listVersions({
    lineageId: lineage.lineageId,
  });
  const seqOf = new Map(versions.map((v) => [v.versionId, v.seq]));
  return {
    lineage,
    rows: versions.map((version) => {
      const from = version.rolledBackFrom === undefined
        ? undefined
        : seqOf.get(version.rolledBackFrom);
      return {
        seq: version.seq,
        versionId: version.versionId,
        createdAt: version.createdAt,
        visibility: version.visibility,
        share: version.share,
        current: version.head,
        ...(from === undefined ? {} : { rolledBackFrom: from }),
        ...(version.shared === undefined ? {} : { shared: version.shared }),
      };
    }),
  };
}

export const requireLineage = async (
  client: Pick<PatternIndexClient, "listLineages">,
  entry: string,
  sources: SlotSources,
): Promise<PatternIndexLineage> => {
  const lineage = await lineageForEntry(client, entry, sources);
  if (lineage === undefined) {
    throw new PatternHistoryError(
      `No versions of ${entry} are kept yet: once this machine has joined an index that keeps them, each cf piece new or cf piece setsrc of it from this file keeps one (a deploy that follows an origin, or of someone else's pattern unchanged, keeps none).`,
    );
  }
  return lineage;
};

/** Where a version stands, in a few words. */
export const standing = (
  version: Pick<HistoryRow, "visibility" | "share">,
): string => {
  if (version.visibility !== "private") return version.visibility;
  switch (version.share) {
    case "pending":
      return "private, being checked to share";
    case "held":
      return "private, held by the privacy check";
    case "error":
      return "private, the check to share failed";
    case "public_elsewhere":
      return "private, the same source is already shared by someone else";
    default:
      return "private";
  }
};

/** The history as lines for a person. */
export const historyLines = (entry: string, rows: HistoryRow[]): string[] => [
  `Versions of ${entry}, newest first:`,
  ...rows.map((row) =>
    `  ${`v${row.seq}`.padEnd(5)} ${
      row.createdAt.slice(0, 16).replace("T", " ")
    }  ${standing(row)}${row.current ? "  (current)" : ""}${
      row.rolledBackFrom === undefined
        ? ""
        : `  restores v${row.rolledBackFrom}`
    }${
      row.shared === undefined
        ? ""
        : `  shared #${row.shared.number} (${
          row.shared.stable ? "stable" : "beta"
        })`
    }`
  ),
  `Restore one with: cf pattern rollback ${shellWord(entry)} <version>`,
];

/** Your lineages as lines for a person. */
export const lineageLines = (
  lineages: readonly PatternIndexLineage[],
): string[] =>
  lineages.length === 0
    ? [
      "No patterns of yours are kept yet: once this machine has joined an index that keeps them, each cf piece new or cf piece setsrc of your own pattern from a file keeps a version.",
    ]
    : lineages.map((lineage) =>
      `${lineage.name ?? lineage.description}: ${lineage.versions} version${
        lineage.versions === 1 ? "" : "s"
      }, newest v${lineage.head.seq} ${standing(lineage.head)}${
        lineage.published === undefined
          ? ` (shown as ${lineage.pseudonym})`
          : ` (published under your name${
            lineage.published.displayName === undefined
              ? ""
              : `, ${lineage.published.displayName}`
          })`
      }`
    );

/**
 * The version `spec` names among `versions`: `3` or `v3` by number, else a
 * version id.
 */
export const findVersion = (
  versions: readonly PatternIndexVersionSummary[],
  spec: string,
): PatternIndexVersionSummary => {
  const number = spec.match(/^v?(\d+)$/i);
  const found = number === null
    ? versions.find((v) => v.versionId === spec)
    : versions.find((v) => v.seq === Number(number[1]));
  if (found === undefined) {
    throw new PatternHistoryError(
      `There is no version ${spec}; cf pattern history lists them.`,
    );
  }
  return found;
};

export interface RollbackDeps {
  client: Pick<
    PatternIndexClient,
    "listLineages" | "listVersions" | "getVersion" | "rollback"
  >;
  sources: SlotSources;
  readFile: (path: string) => Promise<Uint8Array>;
  writeFile: (path: string, bytes: Uint8Array) => Promise<void>;
}

/** What `cf pattern rollback` did. */
export interface RollbackReport {
  /** The version restored. */
  restored: number;

  /**
   * The new version it was kept as; absent when it restored the current
   * version's files, which keeps no new one.
   */
  version?: PatternIndexPublishResponse;

  /** The files written over, relative to the working directory. */
  written: string[];
}

const programRoot = (entry: string, main: string): string => {
  const path = resolve(entry);
  // A program's names are rooted (`/main.tsx`), so the suffix match below
  // ends at a path separator and `domain.tsx` cannot pass for `main.tsx`.
  if (
    !main.startsWith("/") || normalize(main) !== main || !path.endsWith(main)
  ) {
    throw new PatternHistoryError(
      `${entry} is not where this version's entry ${main} lives; run this on the entry file it was deployed from.`,
    );
  }
  return path.slice(0, path.length - main.length);
};

/**
 * Where `name`, a program file's name, lives under `root`.
 *
 * @throws PatternHistoryError for a name that reaches outside `root`; the
 *   index serves the names, and a rollback writes only inside the project.
 */
const diskPath = (root: string, name: string): string => {
  const path = join(root, name);
  if (!path.startsWith(join(root, SEPARATOR))) {
    throw new PatternHistoryError(
      `This version names a file outside the pattern's directory (${name}); nothing was restored.`,
    );
  }
  return path;
};

/**
 * What `readIfThere` returns for a file whose bytes no source package can
 * store: a text file that is not valid UTF-8. It equals no version's contents.
 */
const UNSTORABLE = Symbol("unstorable");

/**
 * The contents of `path` as a source package stores the file `name`, an image
 * as its `data:` URL among them (`decodeDataFile`), `UNSTORABLE` for bytes no
 * package can store, or `undefined` where there is no file. Any other failure
 * to read is thrown, so a file that could not be read is never taken for one
 * that is not there and written over.
 */
const readIfThere = async (
  read: (path: string) => Promise<Uint8Array>,
  path: string,
  name: string,
): Promise<string | typeof UNSTORABLE | undefined> => {
  let bytes: Uint8Array;
  try {
    bytes = await read(path);
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return undefined;
    throw new PatternHistoryError(
      `${relative(Deno.cwd(), path)} could not be read (${
        error instanceof Error ? error.message : String(error)
      }); nothing was restored.`,
    );
  }
  try {
    return decodeDataFile(bytes, name);
  } catch {
    // Decoding fails only for a text file that is not valid UTF-8.
    return UNSTORABLE;
  }
};

/** A version's file, its contents or, withheld, their hash. */
type VersionFile = PatternIndexProgramFile | PatternIndexWithheldFile;

/**
 * Whether `now`, a file as read from disk, is `file` as a version holds it:
 * by contents, or for a data file withheld from the index, by their hash.
 */
const holds = (
  file: VersionFile,
  now: Awaited<ReturnType<typeof readIfThere>>,
): boolean =>
  "contents" in file
    ? now === file.contents
    : typeof now === "string" && dataFileSha256(now) === file.sha256;

/** The files of `files` whose contents on disk under `root` differ. */
const differing = async (
  files: readonly VersionFile[],
  root: string,
  read: (path: string) => Promise<Uint8Array>,
): Promise<VersionFile[]> => {
  const out: VersionFile[] = [];
  for (const file of files) {
    const now = await readIfThere(read, diskPath(root, file.name), file.name);
    if (!holds(file, now)) out.push(file);
  }
  return out;
};

/**
 * Of the files a restore writes, `writing`, those that hold something no
 * version keeps: one of the current version's files that differs from it
 * on disk, or a file only the restored version has that exists on disk.
 * A file the restore leaves alone is never counted.
 */
const unkept = async (
  current: readonly VersionFile[],
  writing: readonly VersionFile[],
  root: string,
  read: (path: string) => Promise<Uint8Array>,
): Promise<string[]> => {
  const kept = new Map(current.map((file) => [file.name, file]));
  const lost: string[] = [];
  for (const file of writing) {
    const path = diskPath(root, file.name);
    const now = await readIfThere(read, path, file.name);
    const was = kept.get(file.name);
    if (now !== undefined && (was === undefined || !holds(was, now))) {
      lost.push(relative(Deno.cwd(), path));
    }
  }
  return lost;
};

/**
 * Refuses a write that a symbolic link would carry outside `root`: the
 * file itself a link, or a directory on its way that resolves elsewhere.
 * Run once the directories exist.
 */
const requireInside = async (root: string, path: string): Promise<void> => {
  const realRoot = await Deno.realPath(root);
  const realDir = await Deno.realPath(dirname(path));
  const link = await Deno.lstat(path).then(
    (info) => info.isSymlink,
    () => false,
  );
  if (
    link ||
    (realDir !== realRoot && !realDir.startsWith(join(realRoot, SEPARATOR)))
  ) {
    throw new PatternHistoryError(
      `${
        relative(Deno.cwd(), path)
      } is reached through a symbolic link; nothing more was restored.`,
    );
  }
};

/**
 * Restores version `spec` of `entry`'s lineage: over the files on disk,
 * then in the index as its newest version, so a write that fails leaves the
 * index where it was. Restoring the current version only writes its files
 * back, which `force` must allow since it loses what differs.
 *
 * @throws PatternHistoryError when there is nothing to restore, when a file
 *   it would write over holds something no version keeps and `force` is
 *   not set, or when the index serves a file outside the pattern's directory.
 */
export async function rollbackEntry(
  entry: string,
  spec: string,
  options: { force?: boolean },
  deps: RollbackDeps,
): Promise<RollbackReport> {
  const { client } = deps;
  const lineage = await requireLineage(client, entry, deps.sources);
  const { versions } = await client.listVersions({
    lineageId: lineage.lineageId,
  });
  const target = findVersion(versions, spec);
  const restored = await client.getVersion({
    versionId: target.versionId,
    includeSource: true,
  });
  if (restored.program === undefined) {
    throw new PatternHistoryError(
      `The index returned no source for v${target.seq}; nothing was restored.`,
    );
  }
  const root = programRoot(entry, restored.program.main);
  const changed = await differing(
    restored.program.files,
    root,
    deps.readFile,
  );
  if (target.head && changed.length === 0) {
    throw new PatternHistoryError(
      `v${target.seq} is already the current version of ${entry}, and the files match it.`,
    );
  }
  // A data file the version kept on the machine that made it, which is not
  // this one: nothing is restored rather than a mix of versions.
  const elsewhere = changed.flatMap((file) =>
    "contents" in file ? [] : [file.name.replace(/^\//, "")]
  );
  if (elsewhere.length > 0) {
    throw new PatternHistoryError(
      `v${target.seq}'s ${elsewhere.join(", ")} ${
        elsewhere.length === 1 ? "was" : "were"
      } kept only on the machine that deployed it, not this one; nothing was restored.`,
    );
  }
  if (!options.force) {
    const head = versions.find((v) => v.head);
    const current = head === undefined || head.versionId === target.versionId
      ? restored
      : await client.getVersion({
        versionId: head.versionId,
        includeSource: true,
      });
    if (current.program === undefined) {
      throw new PatternHistoryError(
        `The index returned no source for the current version, so whether ${entry} has edits no version keeps cannot be told; pass --force to restore anyway.`,
      );
    }
    const lost = await unkept(
      current.program.files,
      changed,
      root,
      deps.readFile,
    );
    if (lost.length > 0) {
      throw new PatternHistoryError(
        `${lost.join(", ")} ha${
          lost.length === 1 ? "s" : "ve"
        } edits that no version keeps; deploy first so they are kept (cf piece setsrc), or pass --force to lose them.`,
      );
    }
  }
  const writes = changed.flatMap((file) => "contents" in file ? [file] : []);
  // Every file is encoded before the first is written, so a version holding a
  // binary file whose contents are not a `data:` URL writes nothing.
  const bytes = writes.map((file) => {
    try {
      return encodeDataFile(file.contents, file.name);
    } catch (error) {
      throw new PatternHistoryError(
        `This version's ${file.name} cannot be written as a file (${
          error instanceof Error ? error.message : String(error)
        }); nothing was restored.`,
      );
    }
  });
  for (const file of writes) {
    const path = diskPath(root, file.name);
    await Deno.mkdir(dirname(path), { recursive: true });
    await requireInside(root, path);
  }
  const written: string[] = [];
  for (const [i, file] of writes.entries()) {
    const path = diskPath(root, file.name);
    await deps.writeFile(path, bytes[i]);
    written.push(relative(Deno.cwd(), path));
  }
  // The index keeps the new head private when the version it restores was;
  // one kept before data files were a reason to is restored private too.
  const version = target.head ? undefined : await client.rollback({
    lineageId: lineage.lineageId,
    toVersionId: target.versionId,
    ...keepPrivateFor(restored.program),
  });
  return {
    restored: target.seq,
    ...(version === undefined ? {} : { version }),
    written,
  };
}

/** The rollback as lines for a person. */
export const rollbackLines = (
  entry: string,
  report: RollbackReport,
): string[] => [
  `Restored v${report.restored} of ${entry}${
    report.version === undefined ? "" : ` as v${report.version.seq ?? "?"}`
  }${
    report.written.length === 0
      ? "; the files on disk already matched it."
      : `, writing ${report.written.join(", ")}.`
  }`,
  `Running pieces still have the old source: cf piece setsrc --cell <piece> ${
    shellWord(entry)
  } deploys it.`,
];

/**
 * The lineage `cf pattern delete` deletes from: an entry file's, or one named
 * by the id the index gave it, for a pattern with no entry file here (an
 * agent's, or one whose file moved).
 */
export type DeleteLineage = { entry: string } | { lineageId: string };

/** What `cf pattern delete` deletes: one version of a lineage, or all of it. */
export type DeleteRequest =
  & { lineage: DeleteLineage }
  & ({ version: string } | { all: true });

/** What `cf pattern delete` reaches. */
export interface DeleteDeps {
  /** The index, as the lineages' owner. */
  client: Pick<
    PatternIndexClient,
    "listLineages" | "listVersions" | "deleteVersion" | "deleteLineage"
  >;

  /** What an entry file's lineage slot is computed from. */
  sources: SlotSources;
}

/** What `cf pattern delete` did. */
export type DeleteReport =
  | {
    /** One version was deleted. */
    deleted: "version";

    /** The id the index knew it by. */
    versionId: string;

    /** Its number in the lineage. */
    seq: number;

    /** Whether it was the lineage's last version, which takes the lineage. */
    lineageDeleted: boolean;

    /** Whether a share still being checked was dropped with it. */
    droppedShare: boolean;

    /** Whether it had been shared, so that copy stays readable by its id. */
    shared: boolean;

    /**
     * The number of the version that is the lineage's newest now, when the
     * one deleted was: the sharing setting covers it from here on.
     */
    newest?: number;
  }
  | {
    /** A whole lineage was deleted. */
    deleted: "lineage";

    /** The id the index knew it by. */
    lineageId: string;

    /** How many versions it had. */
    versions: number;

    /** How many of them had been shared, and so stay readable by id. */
    sharedVersions: number;

    /** How many shares still being checked were dropped with it. */
    droppedShares: number;
  };

/**
 * Helper for {@link deleteKept}, which returns the caller's lineage `named`
 * names.
 *
 * @throws PatternHistoryError when the entry has no lineage, or the caller
 *   has no lineage of that id.
 */
const lineageToDelete = async (
  named: DeleteLineage,
  { client, sources }: DeleteDeps,
): Promise<PatternIndexLineage> => {
  if ("entry" in named) {
    const lineage = await lineageForEntry(client, named.entry, sources);
    if (lineage === undefined) {
      throw new PatternHistoryError(
        `No versions are kept for a file at ${named.entry}; nothing was deleted. For a pattern whose file moved, or that has no file here, cf pattern history --json lists each pattern's lineageId, which --lineage takes.`,
      );
    }
    return lineage;
  }
  const { lineages } = await client.listLineages();
  const lineage = lineages.find((one) => one.lineageId === named.lineageId);
  if (lineage === undefined) {
    throw new PatternHistoryError(
      "No pattern of yours has that id; cf pattern history --json lists them. Nothing was deleted.",
    );
  }
  return lineage;
};

/**
 * Helper for {@link deleteKept}, which rethrows a deletion's failure, as a
 * refusal in words when the index says the lineage changed meanwhile (409:
 * it got a version or lost one) or that what was named is gone (404: another
 * deletion took it).
 */
const changedMeanwhile = (error: unknown): never => {
  if (
    error instanceof PatternIndexError &&
    (error.status === 409 || error.status === 404)
  ) {
    throw new PatternHistoryError(
      "The pattern's versions changed while this ran, so nothing was deleted; cf pattern history lists them as they are now.",
    );
  }
  throw error;
};

/**
 * Deletes what `request` names from the index, for good. The files on disk
 * and running pieces are left as they are.
 *
 * @throws PatternHistoryError when the caller has no such lineage, the
 *   lineage has no such version, or the lineage's versions changed while
 *   this ran, in which case nothing was deleted.
 */
export async function deleteKept(
  request: DeleteRequest,
  deps: DeleteDeps,
): Promise<DeleteReport> {
  const { client } = deps;
  const lineage = await lineageToDelete(request.lineage, deps);
  if ("all" in request) {
    const gone = await client.deleteLineage({ lineageId: lineage.lineageId })
      .catch(changedMeanwhile);
    return {
      deleted: "lineage",
      lineageId: gone.lineageId,
      versions: lineage.versions,
      sharedVersions: lineage.sharedVersions,
      droppedShares: gone.droppedShares,
    };
  }
  const { versions } = await client.listVersions({
    lineageId: lineage.lineageId,
  });
  const target = findVersion(versions, request.version);
  const gone = await client.deleteVersion({ versionId: target.versionId })
    .catch(changedMeanwhile);
  const newest = gone.head === undefined || !target.head
    ? undefined
    : versions.find((version) => version.versionId === gone.head)?.seq;
  return {
    deleted: "version",
    versionId: gone.versionId,
    seq: target.seq,
    lineageDeleted: gone.lineageDeleted,
    droppedShare: gone.droppedShare,
    shared: target.visibility !== "private",
    ...(newest === undefined ? {} : { newest }),
  };
}

/** The deletion as lines for a person. */
export const deleteLines = (report: DeleteReport): string[] => {
  const untouched =
    "Your files and running pieces are as they were, and deploys go on keeping versions unless they say --no-index-version.";
  if (report.deleted === "lineage") {
    return [
      `Deleted the pattern's ${report.versions} version${
        report.versions === 1 ? "" : "s"
      } from the index.${
        report.sharedVersions === 0
          ? ""
          : ` ${report.sharedVersions} had been shared: what was shared is no longer listed, and stays readable by anyone holding its id.`
      }${
        report.droppedShares === 0
          ? ""
          : ` ${report.droppedShares} still being checked to share ${
            report.droppedShares === 1 ? "was" : "were"
          } not shared.`
      }`,
      untouched,
    ];
  }
  return [
    `Deleted v${report.seq} from the index.${
      report.lineageDeleted
        ? " It was the pattern's last version, so its history is gone too."
        : ""
    }${
      report.droppedShare
        ? " It was still being checked to share, and was not shared."
        : ""
    }${
      report.shared
        ? " It had been shared: that copy stays readable by anyone holding its id."
        : ""
    }${
      report.newest === undefined
        ? ""
        : ` v${report.newest} is the newest version now, and your sharing setting covers it: unless it was kept private, it is shared once you have used it in a loom for a day.`
    }`,
    untouched,
  ];
};

/** What `cf pattern stable` did. */
export type StableReport =
  | { status: "stable"; number: number; changed: boolean }
  | { status: "pending" };

/**
 * Makes the entry's newest shared version stable: what search and the
 * catalog show. It passed the privacy check when it was shared, so nothing
 * new is exposed. A share still being checked is made stable instead, so
 * an older version never becomes the findable one by being newest so far.
 * The numbers come from the lineage, as the index keeps them.
 */
export async function makeStable(
  client: Pick<PatternIndexClient, "listVersions" | "shareVersion">,
  lineage: PatternIndexLineage,
  entry: string,
): Promise<StableReport> {
  if (lineage.withdrawn === true) {
    throw new PatternHistoryError(
      `${entry} is not shared: cf pattern share shares it again, on beta.`,
    );
  }
  if (lineage.head.share === "pending") {
    await shareStable(client, lineage.head.versionId, entry);
    return { status: "pending" };
  }
  const latest = lineage.channels?.latest;
  if (latest === undefined) {
    throw new PatternHistoryError(
      `Nothing of ${entry} is shared yet: cf pattern share shares it on beta first.`,
    );
  }
  if (lineage.channels?.stable === latest) {
    return { status: "stable", number: latest, changed: false };
  }
  const { versions } = await client.listVersions({
    lineageId: lineage.lineageId,
  });
  const holder = versions.find((version) => version.shared?.number === latest);
  if (holder === undefined) {
    throw new PatternHistoryError(
      `The version shared as #${latest} of ${entry} is no longer kept: cf pattern share shares the current one, then cf pattern stable.`,
    );
  }
  await shareStable(client, holder.versionId, entry);
  return { status: "stable", number: latest, changed: true };
}

const shareStable = async (
  client: Pick<PatternIndexClient, "shareVersion">,
  versionId: string,
  entry: string,
): Promise<void> => {
  try {
    await client.shareVersion({ versionId, channel: "stable" });
  } catch (error) {
    if (error instanceof PatternIndexError && error.status === 409) {
      throw new PatternHistoryError(
        `A newer version of ${entry} was shared since this looked; run cf pattern stable again.`,
      );
    }
    throw error;
  }
};

/** `cf pattern stable`'s answer as a line. */
export const stableLine = (entry: string, report: StableReport): string =>
  report.status === "pending"
    ? `${entry} is still being checked; once it passes it is stable, and search and the catalog show it.`
    : report.changed
    ? `Shared version #${report.number} of ${entry} is stable: search and the catalog show it.`
    : `Shared version #${report.number} of ${entry} is stable already.`;

/** Which shared version a link names. */
export type LinkChannel = "stable" | "beta" | number;

/** What `cf pattern link` found. */
export interface LinkReport {
  /** The link: the lineage's pseudonym, with `@beta` or `@<n>`. */
  ref: string;

  /** What it names now. */
  link: PatternIndexLink;
}

/**
 * A link to the lineage's shared version on `channel`, checked with the
 * index (`getPattern {ref}`), so it is never one that opens nothing. Asked
 * for stable when nothing is stable yet, it gives beta.
 */
export async function patternLink(
  client: Pick<PatternIndexClient, "getPattern">,
  lineage: PatternIndexLineage,
  entry: string,
  channel: LinkChannel,
): Promise<LinkReport> {
  const tried: readonly LinkChannel[] = channel === "stable"
    ? ["stable", "beta"]
    : [channel];
  for (const each of tried) {
    const ref = each === "stable"
      ? lineage.pseudonym
      : `${lineage.pseudonym}@${each}`;
    try {
      const { link } = await client.getPattern({ ref });
      if (link !== undefined) return { ref, link };
    } catch (error) {
      if (!(error instanceof PatternIndexError && error.status === 404)) {
        throw error;
      }
    }
  }
  throw new PatternHistoryError(
    typeof channel === "number"
      ? `${entry} has no shared version #${channel}.`
      : `Nothing of ${entry} is shared yet, or its share is still being checked: cf pattern share shares it on beta.`,
  );
}

/** The link as a line: what it names, and whose name it shows. */
export const linkLine = (
  entry: string,
  lineage: Pick<PatternIndexLineage, "published">,
  { ref, link }: LinkReport,
): string =>
  `${ref}: ${entry}, ${
    link.channel === "number"
      ? `exactly shared version #${link.number}`
      : `${link.channel} (shared version #${link.number} now)`
  }. ${
    lineage.published === undefined
      ? "It names the pattern, not you."
      : "It shows your name, as the pattern is published under it."
  }`;
