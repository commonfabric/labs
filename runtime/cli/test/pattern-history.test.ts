import { expect } from "@std/expect";
import { join, relative } from "@std/path";
import {
  type PatternIndexClient,
  PatternIndexError,
  type PatternIndexLineage,
  type PatternIndexProgram,
  type PatternIndexVersionSummary,
} from "@commonfabric/pattern-index/client";
import { dataFileSha256 } from "@commonfabric/pattern-index/data-files";
import { decodeDataFile } from "@commonfabric/text/data-file";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import {
  type DeleteDeps,
  deleteKept,
  deleteLines,
  entryHistory,
  historyLines,
  type HistoryRow,
  lineageLines,
  makeStable,
  PatternHistoryError,
  patternLink,
  type RollbackDeps,
  rollbackEntry,
  rollbackLines,
  standing,
} from "../lib/pattern-history.ts";
import { entrySlot, type SlotSources } from "../lib/pattern-versions.ts";

const SOURCES: SlotSources = {
  pathKey: () => Promise.resolve(new Uint8Array(32)),
  checkoutOf: () => Promise.resolve(undefined),
};

const V1 = "export default () => 1;\n";
const V2 = "export default () => 2;\n";

const summary = (
  seq: number,
  more: Partial<PatternIndexVersionSummary> = {},
): PatternIndexVersionSummary => ({
  versionId: `ver-${seq}`,
  lineageId: "lin-1",
  seq,
  patternId: `pat-${seq}`,
  createdAt: `2026-11-16T10:0${seq}:00.000Z`,
  description: "Counts",
  hashtags: [],
  origin: "self",
  visibility: "private",
  share: "none",
  head: false,
  ...more,
});

/** A lineage of `versions` versions whose newest is `head`. */
const lineageOf = (
  head: PatternIndexVersionSummary,
  more: Partial<PatternIndexLineage> = {},
): PatternIndexLineage => ({
  lineageId: "lin-1",
  origin: "self",
  pseudonym: "a-xyz",
  description: "Counts",
  head,
  versions: head.seq,
  sharedVersions: 0,
  tier: 0,
  ...more,
});

describe("pattern-history", () => {
  let dir: string;
  let entry: string;

  beforeEach(async () => {
    dir = await Deno.makeTempDir();
    entry = join(dir, "count.tsx");
    await Deno.writeTextFile(entry, V2);
  });

  afterEach(async () => {
    await Deno.remove(dir, { recursive: true });
  });

  /**
   * A client holding one lineage for `entry` with versions v1 (source V1)
   * and v2 (source V2, current), recording rollbacks. A version `extra`
   * maps to `undefined` is served without its source.
   */
  const indexWith = async (
    slotEntry = entry,
    extra: Record<string, PatternIndexProgram | undefined> = {},
  ) => {
    const lineage: PatternIndexLineage = {
      lineageId: "lin-1",
      slot: await entrySlot(slotEntry, SOURCES),
      origin: "self",
      pseudonym: "a-xyz",
      description: "Counts",
      head: summary(2, { head: true }),
      versions: 2,
      sharedVersions: 0,
      tier: 0,
    };
    const programs: Record<string, PatternIndexProgram | undefined> = {
      "ver-1": {
        main: "/count.tsx",
        files: [{ name: "/count.tsx", contents: V1 }],
      },
      "ver-2": {
        main: "/count.tsx",
        files: [{ name: "/count.tsx", contents: V2 }],
      },
      ...extra,
    };
    const rollbacks: unknown[] = [];
    const client: RollbackDeps["client"] = {
      listLineages: () => Promise.resolve({ lineages: [lineage] }),
      listVersions: () =>
        Promise.resolve({
          lineageId: "lin-1",
          versions: [summary(2, { head: true }), summary(1)],
        }),
      getVersion: ({ versionId }) =>
        Promise.resolve({
          ...summary(Number(versionId.slice(4))),
          keywords: [],
          dependencies: [],
          program: programs[versionId],
        }),
      rollback: (request) => {
        rollbacks.push(request);
        return Promise.resolve({ patternId: "pat-1", created: true, seq: 3 });
      },
    };
    const deps: RollbackDeps = {
      client,
      sources: SOURCES,
      readFile: (path) => Deno.readFile(path),
      writeFile: (path, bytes) => Deno.writeFile(path, bytes),
    };
    return { deps, rollbacks };
  };

  describe("entryHistory()", () => {
    it("lists the entry's versions newest first and marks the current one", async () => {
      const { deps } = await indexWith();

      const { rows } = await entryHistory(deps.client, entry, SOURCES);

      expect(rows.map((r) => [r.seq, r.current])).toEqual([[2, true], [
        1,
        false,
      ]]);
      expect(historyLines("count.tsx", rows)[1]).toContain("(current)");
    });

    it("marks each shared version's number and channel, and nothing on one never shared", () => {
      const row: HistoryRow = {
        seq: 2,
        versionId: "ver-2",
        createdAt: "2026-11-16T10:02:00.000Z",
        visibility: "shared",
        share: "exposed",
        current: true,
      };
      const lines = historyLines("count.tsx", [
        { ...row, shared: { number: 3, stable: false } },
        { ...row, seq: 1, current: false, shared: { number: 1, stable: true } },
        {
          ...row,
          seq: 0,
          current: false,
          visibility: "private",
          share: "none",
        },
      ]);

      expect(lines[1]).toContain("shared #3 (beta)");
      expect(lines[2]).toContain("shared #1 (stable)");
      expect(lines[3]).not.toContain("shared #");
    });

    it("throws saying deploys keep versions for an entry with none", async () => {
      const { deps } = await indexWith(join(dir, "other.tsx"));

      await expect(entryHistory(deps.client, entry, SOURCES)).rejects.toThrow(
        PatternHistoryError,
      );
    });
  });

  describe("standing()", () => {
    it("says why a private version is not shared, and gives any other visibility alone", () => {
      const cases: [Parameters<typeof standing>[0], string][] = [
        [{ visibility: "private", share: "none" }, "private"],
        [
          { visibility: "private", share: "pending" },
          "private, being checked to share",
        ],
        [
          { visibility: "private", share: "held" },
          "private, held by the privacy check",
        ],
        [
          { visibility: "private", share: "error" },
          "private, the check to share failed",
        ],
        [
          { visibility: "private", share: "public_elsewhere" },
          "private, the same source is already shared by someone else",
        ],
        [{ visibility: "shared", share: "held" }, "shared"],
        [{ visibility: "published", share: "exposed" }, "published"],
      ];

      for (const [version, expected] of cases) {
        expect(standing(version)).toBe(expected);
      }
    });
  });

  describe("lineageLines()", () => {
    it("says how versions come to be kept when none are", () => {
      const lines = lineageLines([]);

      expect(lines).toHaveLength(1);
      expect(lines[0]).toContain("No patterns of yours are kept yet");
    });

    it("gives each lineage's name, count, newest version, and whose name it shows", () => {
      const profile = { space: "did:key:z6Mk-ada" };

      expect(lineageLines([
        lineageOf(summary(1, { head: true }), { name: "Counter" }),
        lineageOf(
          summary(3, { head: true, visibility: "published", share: "exposed" }),
          { published: { profile, displayName: "Ada", since: "2026-11-16" } },
        ),
        lineageOf(
          summary(2, { head: true, share: "held" }),
          { published: { profile, since: "2026-11-16" } },
        ),
      ])).toEqual([
        "Counter: 1 version, newest v1 private (shown as a-xyz)",
        "Counts: 3 versions, newest v3 published (published under your name, Ada)",
        "Counts: 2 versions, newest v2 private, held by the privacy check (published under your name)",
      ]);
    });
  });

  describe("rollbackEntry()", () => {
    it("writes the current version's files back with force, keeping no new version", async () => {
      const { deps, rollbacks } = await indexWith();
      await Deno.writeTextFile(entry, "export default () => 99;\n");

      const report = await rollbackEntry(entry, "2", { force: true }, deps);

      expect(await Deno.readTextFile(entry)).toBe(V2);
      expect(report.version).toBeUndefined();
      expect(rollbacks).toEqual([]);
    });

    it("refuses, writing nothing, over a file only the restored version has whose contents no version keeps", async () => {
      const helper = join(dir, "helper.ts");
      const { deps, rollbacks } = await indexWith(entry, {
        "ver-1": {
          main: "/count.tsx",
          files: [
            { name: "/count.tsx", contents: V1 },
            { name: "/helper.ts", contents: "export const x = 1;\n" },
          ],
        },
      });
      await Deno.writeTextFile(helper, "export const x = 'mine';\n");

      await expect(rollbackEntry(entry, "1", {}, deps)).rejects.toThrow(
        "edits that no version keeps",
      );
      expect(await Deno.readTextFile(helper)).toBe(
        "export const x = 'mine';\n",
      );
      expect(await Deno.readTextFile(entry)).toBe(V2);
      expect(rollbacks).toEqual([]);
    });

    it("takes an image on disk as the version holding it, and restores its bytes", async () => {
      // A source package holds an image as its `data:` URL, and the file on
      // disk is the image's bytes; the two are one file.

      const glaze = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x00, 0xff]);
      const stored = decodeDataFile(glaze, "/glaze.png");
      const image = join(dir, "glaze.png");
      const { deps } = await indexWith(entry, {
        "ver-1": {
          main: "/count.tsx",
          files: [
            { name: "/count.tsx", contents: V1 },
            { name: "/glaze.png", contents: stored },
          ],
        },
        "ver-2": {
          main: "/count.tsx",
          files: [
            { name: "/count.tsx", contents: V2 },
            { name: "/glaze.png", contents: stored },
          ],
        },
      });
      await Deno.writeFile(image, glaze);

      const report = await rollbackEntry(entry, "1", {}, deps);

      expect(report.written.some((path) => path.endsWith("glaze.png")))
        .toBe(false);
      expect(await Deno.readFile(image)).toEqual(glaze);

      await Deno.remove(image);
      await rollbackEntry(entry, "2", { force: true }, deps);

      expect(await Deno.readFile(image)).toEqual(glaze);
    });

    it("refuses, writing nothing, a version whose image holds no `data:` URL", async () => {
      // The entry file comes first, so a rollback that encoded each file as
      // it wrote it would have written the entry before refusing the image.

      const { deps, rollbacks } = await indexWith(entry, {
        "ver-1": {
          main: "/count.tsx",
          files: [
            { name: "/count.tsx", contents: V1 },
            { name: "/glaze.png", contents: "not a data URL" },
          ],
        },
      });

      await expect(rollbackEntry(entry, "1", { force: true }, deps)).rejects
        .toThrow(
          "This version's /glaze.png cannot be written as a file (Data file " +
            "`/glaze.png` does not hold an `image/png` `data:` URL.); nothing " +
            "was restored.",
        );
      expect(await Deno.readTextFile(entry)).toBe(V2);
      await expect(Deno.stat(join(dir, "glaze.png"))).rejects.toThrow();
      expect(rollbacks).toEqual([]);
    });

    it("refuses a version naming a file outside the pattern's directory, writing nothing", async () => {
      const { deps, rollbacks } = await indexWith(entry, {
        "ver-1": {
          main: "/count.tsx",
          files: [
            { name: "/count.tsx", contents: V1 },
            { name: "/../escaped.txt", contents: "x" },
          ],
        },
      });

      await expect(rollbackEntry(entry, "1", { force: true }, deps)).rejects
        .toThrow("outside the pattern's directory");
      await expect(Deno.stat(join(dir, "..", "escaped.txt"))).rejects.toThrow();
      expect(await Deno.readTextFile(entry)).toBe(V2);
      expect(rollbacks).toEqual([]);
    });

    it("restores over an edited file the restored version leaves alone", async () => {
      const notes = join(dir, "notes.ts");
      const { deps, rollbacks } = await indexWith(entry, {
        "ver-2": {
          main: "/count.tsx",
          files: [
            { name: "/count.tsx", contents: V2 },
            { name: "/notes.ts", contents: "export const n = 2;\n" },
          ],
        },
      });
      await Deno.writeTextFile(notes, "export const n = 'edited';\n");

      await rollbackEntry(entry, "1", {}, deps);

      expect(await Deno.readTextFile(entry)).toBe(V1);
      expect(await Deno.readTextFile(notes)).toBe(
        "export const n = 'edited';\n",
      );
      expect(rollbacks).toHaveLength(1);
    });

    it("refuses, writing nothing, when a file it would write cannot be read", async () => {
      const { deps, rollbacks } = await indexWith();

      await expect(rollbackEntry(entry, "1", {}, {
        ...deps,
        readFile: () => Promise.reject(new Deno.errors.PermissionDenied()),
      })).rejects.toThrow("could not be read");
      expect(await Deno.readTextFile(entry)).toBe(V2);
      expect(rollbacks).toEqual([]);
    });

    it("refuses, writing nothing, a file reached through a symbolic link out of the pattern's directory", async () => {
      const outside = await Deno.makeTempDir();
      try {
        await Deno.symlink(outside, join(dir, "lib"));
        const { deps, rollbacks } = await indexWith(entry, {
          "ver-1": {
            main: "/count.tsx",
            files: [
              { name: "/count.tsx", contents: V1 },
              { name: "/lib/helper.ts", contents: "export const x = 1;\n" },
            ],
          },
        });

        await expect(rollbackEntry(entry, "1", { force: true }, deps)).rejects
          .toThrow("symbolic link");
        await expect(Deno.stat(join(outside, "helper.ts"))).rejects.toThrow();
        expect(await Deno.readTextFile(entry)).toBe(V2);
        expect(rollbacks).toEqual([]);
      } finally {
        await Deno.remove(outside, { recursive: true });
      }
    });

    it("refuses an entry file whose name only ends like the version's entry", async () => {
      const other = join(dir, "account.tsx");
      await Deno.writeTextFile(other, V2);
      const { deps } = await indexWith(other);

      await expect(rollbackEntry(other, "1", {}, {
        ...deps,
        client: {
          ...deps.client,
          getVersion: () =>
            Promise.resolve({
              ...summary(1),
              keywords: [],
              dependencies: [],
              program: {
                main: "count.tsx",
                files: [{ name: "count.tsx", contents: V1 }],
              },
            }),
        },
      })).rejects.toThrow("is not where this version's entry");
    });

    it("leaves the index where it was when writing the files fails", async () => {
      const { deps, rollbacks } = await indexWith();

      await expect(rollbackEntry(entry, "1", {}, {
        ...deps,
        writeFile: () => Promise.reject(new Error("disk full")),
      })).rejects.toThrow("disk full");
      expect(rollbacks).toEqual([]);
    });

    it("restores an earlier version in the index and over the file", async () => {
      const { deps, rollbacks } = await indexWith();

      const report = await rollbackEntry(entry, "v1", {}, deps);

      expect(rollbacks).toEqual([{ lineageId: "lin-1", toVersionId: "ver-1" }]);
      expect(await Deno.readTextFile(entry)).toBe(V1);
      expect(report.restored).toBe(1);
      expect(report.version?.seq).toBe(3);
    });

    it("keeps the new head private when the version it restores has a data file that may be the person's own", async () => {
      const { deps, rollbacks } = await indexWith(entry, {
        "ver-1": {
          main: "/count.tsx",
          files: [
            { name: "/count.tsx", contents: V1 },
            { name: "/notes.json", contents: "{}" },
          ],
          dataFiles: ["/notes.json"],
        },
      });

      await rollbackEntry(entry, "1", {}, deps);

      expect(rollbacks).toEqual([
        { lineageId: "lin-1", toVersionId: "ver-1", keepPrivate: true },
      ]);
    });

    it("refuses, writing nothing anywhere, a version whose data file was kept on another machine", async () => {
      const notes = join(dir, "notes.json");
      await Deno.writeTextFile(notes, '{"mine":1}');
      const withheld = {
        main: "/count.tsx",
        dataFiles: ["/notes.json"],
      };
      const { deps, rollbacks } = await indexWith(entry, {
        "ver-1": {
          ...withheld,
          files: [
            { name: "/count.tsx", contents: V1 },
            { name: "/notes.json", sha256: dataFileSha256('{"theirs":1}') },
          ],
        },
        "ver-2": {
          ...withheld,
          files: [
            { name: "/count.tsx", contents: V2 },
            { name: "/notes.json", sha256: dataFileSha256('{"mine":1}') },
          ],
        },
      });

      await expect(rollbackEntry(entry, "1", {}, deps)).rejects.toThrow(
        "v1's notes.json was kept only on the machine that deployed it, not this one; nothing was restored.",
      );
      expect(rollbacks).toEqual([]);
      expect(await Deno.readTextFile(entry)).toBe(V2);
      expect(await Deno.readTextFile(notes)).toBe('{"mine":1}');

      // Said first, even over an edit no version keeps.
      await Deno.writeTextFile(notes, '{"edited":1}');
      await expect(rollbackEntry(entry, "1", {}, deps)).rejects.toThrow(
        "v1's notes.json was kept only on the machine that deployed it",
      );
    });

    it("takes a withheld data file matching its hash on disk as restored, and restores the rest", async () => {
      await Deno.writeTextFile(join(dir, "notes.json"), '{"same":1}');
      const notes = {
        name: "/notes.json",
        sha256: dataFileSha256('{"same":1}'),
      };
      const { deps, rollbacks } = await indexWith(entry, {
        "ver-1": {
          main: "/count.tsx",
          files: [{ name: "/count.tsx", contents: V1 }, notes],
          dataFiles: ["/notes.json"],
        },
        "ver-2": {
          main: "/count.tsx",
          files: [{ name: "/count.tsx", contents: V2 }, notes],
          dataFiles: ["/notes.json"],
        },
      });

      const report = await rollbackEntry(entry, "1", {}, deps);

      expect(await Deno.readTextFile(entry)).toBe(V1);
      expect(report.written).toEqual([relative(Deno.cwd(), entry)]);
      expect(rollbacks.length).toBe(1);
    });

    it("refuses, writing nothing anywhere, over edits no version keeps", async () => {
      const { deps, rollbacks } = await indexWith();
      await Deno.writeTextFile(entry, "export default () => 99;\n");

      await expect(rollbackEntry(entry, "1", {}, deps)).rejects.toThrow(
        "edits that no version keeps",
      );
      expect(rollbacks).toEqual([]);
      expect(await Deno.readTextFile(entry)).toBe(
        "export default () => 99;\n",
      );
    });

    it("writes over edits no version keeps with force", async () => {
      const { deps } = await indexWith();
      await Deno.writeTextFile(entry, "export default () => 99;\n");

      await rollbackEntry(entry, "1", { force: true }, deps);

      expect(await Deno.readTextFile(entry)).toBe(V1);
    });

    it("takes a file that is not valid UTF-8 as an edit no version keeps, and writes over it with force", async () => {
      const { deps } = await indexWith();
      const unstorable = new Uint8Array([0xff, 0xfe, 0x00]);
      await Deno.writeFile(entry, unstorable);

      await expect(rollbackEntry(entry, "1", {}, deps)).rejects.toThrow(
        "edits that no version keeps",
      );
      expect(await Deno.readFile(entry)).toEqual(unstorable);

      await rollbackEntry(entry, "1", { force: true }, deps);

      expect(await Deno.readTextFile(entry)).toBe(V1);
    });

    it("refuses to restore the current version over matching files, and a version that does not exist", async () => {
      const { deps, rollbacks } = await indexWith();

      await expect(rollbackEntry(entry, "2", {}, deps)).rejects.toThrow(
        "already the current version",
      );
      await expect(rollbackEntry(entry, "7", {}, deps)).rejects.toThrow(
        "There is no version 7",
      );
      expect(rollbacks).toEqual([]);
    });

    it("refuses, writing nothing, a version the index serves without its source", async () => {
      const { deps, rollbacks } = await indexWith(entry, {
        "ver-1": undefined,
      });

      await expect(rollbackEntry(entry, "1", { force: true }, deps)).rejects
        .toThrow("The index returned no source for v1; nothing was restored.");
      expect(await Deno.readTextFile(entry)).toBe(V2);
      expect(rollbacks).toEqual([]);
    });

    it("refuses without force, writing nothing, when the current version comes without its source, and restores with force", async () => {
      const { deps, rollbacks } = await indexWith(entry, {
        "ver-2": undefined,
      });

      await expect(rollbackEntry(entry, "1", {}, deps)).rejects.toThrow(
        "The index returned no source for the current version",
      );
      expect(await Deno.readTextFile(entry)).toBe(V2);
      expect(rollbacks).toEqual([]);

      await rollbackEntry(entry, "1", { force: true }, deps);

      expect(await Deno.readTextFile(entry)).toBe(V1);
      expect(rollbacks).toHaveLength(1);
    });
  });

  describe("deleteKept()", () => {
    /** An index of one lineage with two versions, recording what it deletes. */
    const deleting = (more: Partial<PatternIndexLineage> = {}) => {
      const deleted: unknown[] = [];
      const client: DeleteDeps["client"] = {
        listLineages: () =>
          Promise.resolve({
            lineages: [
              lineageOf(summary(2, { head: true }), {
                slot: "",
                ...more,
              }),
            ],
          }),
        listVersions: () =>
          Promise.resolve({
            lineageId: "lin-1",
            versions: [
              summary(2, { head: true, visibility: "shared" }),
              summary(1),
            ],
          }),
        deleteVersion: (request) => {
          deleted.push(request);
          return Promise.resolve({
            versionId: request.versionId,
            deleted: true,
            lineageDeleted: false,
            droppedShare: false,
            // The index names the head whichever version was deleted.
            head: request.versionId === "ver-2" ? "ver-1" : "ver-2",
          });
        },
        deleteLineage: (request) => {
          deleted.push(request);
          return Promise.resolve({
            lineageId: request.lineageId,
            deleted: 2,
            droppedShares: 1,
          });
        },
      };
      return { deps: { client, sources: SOURCES }, deleted };
    };
    const kept = async () => ({ slot: await entrySlot(entry, SOURCES) });
    const ofEntry = () => ({ lineage: { entry } });

    it("deletes the one version of the entry's lineage a number names, and says whether it had been shared", async () => {
      const { deps, deleted } = deleting(await kept());

      const private1 = await deleteKept({ ...ofEntry(), version: "1" }, deps);
      const shared2 = await deleteKept({ ...ofEntry(), version: "v2" }, deps);

      expect(deleted).toEqual([{ versionId: "ver-1" }, { versionId: "ver-2" }]);
      expect(private1).toEqual({
        deleted: "version",
        versionId: "ver-1",
        seq: 1,
        lineageDeleted: false,
        droppedShare: false,
        shared: false,
      });
      expect(private1).not.toHaveProperty("newest");
      expect(shared2).toMatchObject({ seq: 2, shared: true, newest: 1 });
    });

    it("deletes nothing for a version number the lineage does not have, or an entry with no lineage", async () => {
      const { deps, deleted } = deleting(await kept());

      await expect(deleteKept({ ...ofEntry(), version: "7" }, deps)).rejects
        .toThrow(PatternHistoryError);
      await expect(
        deleteKept(
          { lineage: { entry: join(dir, "other.tsx") }, all: true },
          deps,
        ),
      ).rejects.toThrow(/--lineage takes/);
      expect(deleted).toEqual([]);
    });

    it("deletes the entry's whole lineage only when asked for all of it", async () => {
      const { deps, deleted } = deleting({
        ...await kept(),
        sharedVersions: 1,
      });

      const report = await deleteKept({ ...ofEntry(), all: true }, deps);

      expect(deleted).toEqual([{ lineageId: "lin-1" }]);
      expect(report).toEqual({
        deleted: "lineage",
        lineageId: "lin-1",
        versions: 2,
        sharedVersions: 1,
        droppedShares: 1,
      });
    });

    it("deletes from a lineage named by its id, and nothing for an id that is not the caller's", async () => {
      const { deps, deleted } = deleting();

      await deleteKept({ lineage: { lineageId: "lin-1" }, version: "1" }, deps);
      await deleteKept({ lineage: { lineageId: "lin-1" }, all: true }, deps);
      await expect(
        deleteKept({ lineage: { lineageId: "lin-2" }, all: true }, deps),
      ).rejects.toThrow(PatternHistoryError);

      expect(deleted).toEqual([{ versionId: "ver-1" }, { lineageId: "lin-1" }]);
    });

    it("says nothing was deleted when the lineage's versions changed while it ran", async () => {
      const { deps } = deleting(await kept());
      for (const status of [404, 409]) {
        const racing: DeleteDeps = {
          ...deps,
          client: {
            ...deps.client,
            deleteVersion: () =>
              Promise.reject(new PatternIndexError("deleteVersion", status)),
            deleteLineage: () =>
              Promise.reject(new PatternIndexError("deleteLineage", status)),
          },
        };

        await expect(deleteKept({ ...ofEntry(), version: "1" }, racing))
          .rejects.toThrow(/changed while this ran, so nothing was deleted/);
        await expect(deleteKept({ ...ofEntry(), all: true }, racing))
          .rejects.toThrow(/changed while this ran, so nothing was deleted/);
      }
    });
  });

  describe("deleteLines()", () => {
    const gone = {
      deleted: "version" as const,
      versionId: "ver-2",
      seq: 2,
      lineageDeleted: false,
      droppedShare: false,
      shared: false,
    };

    it("says a shared version's copy stays readable, and only then", () => {
      expect(deleteLines(gone)[0]).toBe("Deleted v2 from the index.");
      expect(deleteLines({ ...gone, shared: true })[0]).toBe(
        "Deleted v2 from the index. It had been shared: that copy stays readable by anyone holding its id.",
      );
    });

    it("says which version is newest now and that the sharing setting covers it, when the newest was deleted", () => {
      expect(deleteLines({ ...gone, newest: 1 })[0]).toBe(
        "Deleted v2 from the index. v1 is the newest version now, and your sharing setting covers it: unless it was kept private, it is shared once you have used it in a loom for a day.",
      );
    });

    it("says a share still being checked was not shared", () => {
      expect(deleteLines({ ...gone, droppedShare: true })[0]).toBe(
        "Deleted v2 from the index. It was still being checked to share, and was not shared.",
      );
    });

    it("says how many versions a deleted lineage had and how many stay readable", () => {
      expect(
        deleteLines({
          deleted: "lineage",
          lineageId: "lin-1",
          versions: 3,
          sharedVersions: 1,
          droppedShares: 0,
        })[0],
      ).toBe(
        "Deleted the pattern's 3 versions from the index. 1 had been shared: what was shared is no longer listed, and stays readable by anyone holding its id.",
      );
    });
  });

  describe("rollbackLines()", () => {
    it("names the new version and the files written, or says the files already matched", () => {
      expect(rollbackLines("my count.tsx", {
        restored: 1,
        version: { patternId: "pat-1", created: true, seq: 3 },
        written: ["count.tsx", "helper.ts"],
      })).toEqual([
        "Restored v1 of my count.tsx as v3, writing count.tsx, helper.ts.",
        "Running pieces still have the old source: cf piece setsrc --cell <piece> 'my count.tsx' deploys it.",
      ]);
      expect(rollbackLines("count.tsx", { restored: 2, written: [] })[0])
        .toBe(
          "Restored v2 of count.tsx; the files on disk already matched it.",
        );
    });
  });

  describe("makeStable()", () => {
    const shared = lineageOf(
      summary(2, { head: true, visibility: "shared", share: "exposed" }),
      { channels: { latest: 1, beta: 1 } },
    );
    /**
     * A client whose v1 holds share #1, recording each version made stable
     * into `stabled` once `outcome` resolves.
     */
    const clientSharing = (
      outcome: () => Promise<void>,
      stabled: unknown[] = [],
    ): Pick<PatternIndexClient, "listVersions" | "shareVersion"> => ({
      listVersions: () =>
        Promise.resolve({
          lineageId: "lin-1",
          versions: [
            summary(2, { head: true }),
            summary(1, { shared: { number: 1, stable: false } }),
          ],
        }),
      shareVersion: async (request) => {
        await outcome();
        stabled.push(request);
        return {
          versionId: request.versionId,
          patternId: "pat-1",
          visibility: "shared",
          share: "exposed",
          changed: true,
        };
      },
    });

    it("makes a share still being checked stable, rather than an older share", async () => {
      const stabled: unknown[] = [];
      const report = await makeStable(
        clientSharing(() => Promise.resolve(), stabled),
        lineageOf(summary(2, { head: true, share: "pending" }), {
          channels: { latest: 1, beta: 1 },
        }),
        "count.tsx",
      );

      expect(report).toEqual({ status: "pending" });
      expect(stabled).toEqual([{ versionId: "ver-2", channel: "stable" }]);
    });

    it("changes nothing when the newest share is stable already", async () => {
      const stabled: unknown[] = [];
      const report = await makeStable(
        clientSharing(() => Promise.resolve(), stabled),
        lineageOf(shared.head, { channels: { latest: 1, stable: 1 } }),
        "count.tsx",
      );

      expect(report).toEqual({ status: "stable", number: 1, changed: false });
      expect(stabled).toEqual([]);
    });

    it("refuses, changing nothing, a lineage that is unshared, never shared, or whose newest share is no longer kept", async () => {
      const stabled: unknown[] = [];
      const client = clientSharing(() => Promise.resolve(), stabled);

      await expect(
        makeStable(client, { ...shared, withdrawn: true }, "count.tsx"),
      ).rejects.toThrow("count.tsx is not shared");
      await expect(
        makeStable(client, { ...shared, channels: {} }, "count.tsx"),
      ).rejects.toThrow("Nothing of count.tsx is shared yet");
      await expect(
        makeStable(client, { ...shared, channels: { latest: 4 } }, "count.tsx"),
      ).rejects.toThrow("shared as #4 of count.tsx is no longer kept");
      expect(stabled).toEqual([]);
    });

    it("makes the version holding the newest share stable", async () => {
      const stabled: unknown[] = [];
      const report = await makeStable(
        clientSharing(() => Promise.resolve(), stabled),
        shared,
        "count.tsx",
      );

      expect(report).toEqual({ status: "stable", number: 1, changed: true });
      expect(stabled).toEqual([{ versionId: "ver-1", channel: "stable" }]);
    });

    it("says to run again when the index answers that a newer version was shared, and passes any other failure on", async () => {
      await expect(makeStable(
        clientSharing(() =>
          Promise.reject(new PatternIndexError("shareVersion", 409))
        ),
        shared,
        "count.tsx",
      )).rejects.toThrow(
        new PatternHistoryError(
          "A newer version of count.tsx was shared since this looked; run cf pattern stable again.",
        ),
      );

      const failure = new PatternIndexError("shareVersion", 500);
      await expect(makeStable(
        clientSharing(() => Promise.reject(failure)),
        shared,
        "count.tsx",
      )).rejects.toBe(failure);
    });
  });

  describe("patternLink()", () => {
    const lineage = lineageOf(summary(2, { head: true }));
    const beta = {
      ref: "a-xyz@beta",
      channel: "beta" as const,
      number: 1,
      stable: false,
    };

    it("gives beta when asked for stable and nothing is stable", async () => {
      const asked: string[] = [];
      const report = await patternLink(
        {
          getPattern: ({ ref = "" }) => {
            asked.push(ref);
            return ref === "a-xyz"
              ? Promise.reject(new PatternIndexError("getPattern", 404))
              : Promise.resolve({
                patternId: "pat-1",
                createdAt: "2026-11-16T10:01:00.000Z",
                description: "Counts",
                hashtags: [],
                dependencies: [],
                link: beta,
              });
          },
        },
        lineage,
        "count.tsx",
        "stable",
      );

      expect(asked).toEqual(["a-xyz", "a-xyz@beta"]);
      expect(report).toEqual({ ref: "a-xyz@beta", link: beta });
    });

    it("passes on a failure other than finding nothing, trying no other channel", async () => {
      const asked: string[] = [];
      const failure = new PatternIndexError("getPattern", 500);

      await expect(patternLink(
        {
          getPattern: ({ ref = "" }) => {
            asked.push(ref);
            return Promise.reject(failure);
          },
        },
        lineage,
        "count.tsx",
        "stable",
      )).rejects.toBe(failure);
      expect(asked).toEqual(["a-xyz"]);
    });
  });
});
