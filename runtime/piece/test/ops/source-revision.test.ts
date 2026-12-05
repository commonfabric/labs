import { expect } from "@std/expect";
import { Identity } from "@commonfabric/identity";
import { Runtime } from "@commonfabric/runner";
import { StorageManager } from "@commonfabric/runner/storage/cache.deno";
import { decodeDataFile } from "@commonfabric/text/data-file";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { revisedPieceSourceProgram } from "../../src/ops/source-revision.ts";

const signer = await Identity.fromPassphrase("piece source revision");

/** A picture's bytes as a source package stores them. */
const PICTURE = decodeDataFile(
  Uint8Array.from({ length: 64 }, (_, i) => i),
  "hero.png",
);

/** An entry that reads each of `reads` with `dataFile()`. */
const entryReading = (...reads: string[]) =>
  [
    "import { dataFile, pattern } from 'commonfabric';",
    ...reads.map((path, i) => `const D${i} = dataFile.url('${path}');`),
    `export default pattern(() => ({ data: [${
      reads.map((_, i) => `D${i}`).join(", ")
    }] }));`,
    "",
  ].join("\n");

/** The names of a program's files, sorted. */
const names = (program: { files: { name: string }[] }) =>
  program.files.map((file) => file.name).sort();

describe("source-revision", () => {
  let storageManager: ReturnType<typeof StorageManager.emulate>;
  let runtime: Runtime;

  beforeEach(() => {
    storageManager = StorageManager.emulate({ as: signer });
    runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager,
    });
  });

  afterEach(async () => {
    await runtime?.dispose();
    await storageManager?.close();
  });

  describe("revisedPieceSourceProgram", () => {
    it("reproduces the current program when nothing is changed", async () => {
      const current = {
        entry: "/main.tsx",
        files: [
          { name: "/main.tsx", contents: entryReading("./note.txt") },
          { name: "/note.txt", contents: "hello" },
        ],
        dataFiles: ["/note.txt"],
        pattern: { identity: "x", symbol: "named" },
      };

      const { program, dropped } = await revisedPieceSourceProgram(
        runtime,
        current,
        [],
      );

      expect(names(program)).toEqual(["/main.tsx", "/note.txt"]);
      expect(program.dataFiles).toEqual(["/note.txt"]);
      expect(program.mainExport).toBe("named");
      expect(dropped).toEqual([]);
    });

    it("leaves out a text data file the revised source stops reading, and reports it", async () => {
      const { program, dropped } = await revisedPieceSourceProgram(
        runtime,
        {
          entry: "/main.tsx",
          files: [
            { name: "/main.tsx", contents: entryReading("./note.txt") },
            { name: "/note.txt", contents: "hello" },
          ],
          dataFiles: ["/note.txt"],
        },
        [{ name: "/main.tsx", contents: entryReading() }],
      );

      expect(names(program)).toEqual(["/main.tsx"]);
      expect(dropped).toEqual(["/note.txt"]);
    });

    it("carries a data file the source does not name, as setsrc takes a --datafile", async () => {
      const { program, dropped } = await revisedPieceSourceProgram(
        runtime,
        {
          entry: "/main.tsx",
          files: [
            { name: "/main.tsx", contents: entryReading() },
            { name: "/extra.txt", contents: "shipped, not read" },
          ],
          dataFiles: ["/extra.txt"],
        },
        [{ name: "/main.tsx", contents: entryReading() + "// revised\n" }],
      );

      expect(names(program)).toEqual(["/extra.txt", "/main.tsx"]);
      expect(program.dataFiles).toEqual(["/extra.txt"]);
      expect(dropped).toEqual([]);
    });

    it("keeps a binary media file the revised source stops reading, since no revision can write it back", async () => {
      const { program, dropped } = await revisedPieceSourceProgram(
        runtime,
        {
          entry: "/main.tsx",
          files: [
            { name: "/main.tsx", contents: entryReading("./hero.png") },
            { name: "/hero.png", contents: PICTURE },
          ],
          dataFiles: ["/hero.png"],
        },
        [{ name: "/main.tsx", contents: entryReading() }],
      );

      expect(program.files).toContainEqual({
        name: "/hero.png",
        contents: PICTURE,
      });
      expect(program.dataFiles).toEqual(["/hero.png"]);
      expect(dropped).toEqual([]);
    });

    it("keeps a binary media file the revised source still reads, once", async () => {
      const { program } = await revisedPieceSourceProgram(
        runtime,
        {
          entry: "/main.tsx",
          files: [
            { name: "/main.tsx", contents: entryReading("./hero.png") },
            { name: "/hero.png", contents: PICTURE },
          ],
          dataFiles: ["/hero.png"],
        },
        [{
          name: "/main.tsx",
          contents: entryReading("./hero.png") + "// revised\n",
        }],
      );

      expect(names(program)).toEqual(["/hero.png", "/main.tsx"]);
      expect(program.dataFiles).toEqual(["/hero.png"]);
    });

    it("carries every data file when the current source no longer resolves", async () => {
      // The current entry imports a module the tree lacks; the revision is
      // what fixes it, so it has to be accepted.

      const { program } = await revisedPieceSourceProgram(
        runtime,
        {
          entry: "/main.tsx",
          files: [
            {
              name: "/main.tsx",
              contents: "import { x } from './gone.ts';\n" +
                entryReading("./note.txt"),
            },
            { name: "/note.txt", contents: "hello" },
          ],
          dataFiles: ["/note.txt"],
        },
        [{ name: "/main.tsx", contents: entryReading() }],
      );

      expect(names(program)).toEqual(["/main.tsx", "/note.txt"]);
    });

    it("keeps a test entry and the module only it imports as source roots", async () => {
      const { program, dropped } = await revisedPieceSourceProgram(
        runtime,
        {
          entry: "/main.tsx",
          files: [
            { name: "/main.tsx", contents: entryReading() },
            {
              name: "/main.test.tsx",
              contents: "import { fixture } from './fixture.ts';\n" +
                "export default fixture;\n",
            },
            { name: "/fixture.ts", contents: "export const fixture = 1;\n" },
          ],
          sourceRoots: ["/main.test.tsx"],
        },
        [{ name: "/fixture.ts", contents: "export const fixture = 2;\n" }],
      );

      expect(program.sourceRoots).toEqual(["/main.test.tsx"]);
      expect(program.files).toContainEqual({
        name: "/fixture.ts",
        contents: "export const fixture = 2;\n",
      });
      expect(dropped).toEqual([]);
    });

    it("refuses a changed file nothing reaches, naming it", async () => {
      await expect(revisedPieceSourceProgram(
        runtime,
        {
          entry: "/main.tsx",
          files: [{ name: "/main.tsx", contents: entryReading() }],
        },
        [{ name: "/lib/orphan.ts", contents: "export const y = 1;\n" }],
      )).rejects.toThrow('"/lib/orphan.ts" would not be part of');
    });

    it("refuses to write a binary media file, naming it", async () => {
      await expect(revisedPieceSourceProgram(
        runtime,
        {
          entry: "/main.tsx",
          files: [
            { name: "/main.tsx", contents: entryReading("./hero.png") },
            { name: "/hero.png", contents: PICTURE },
          ],
          dataFiles: ["/hero.png"],
        },
        [{ name: "/hero.png", contents: "not a picture" }],
      )).rejects.toThrow('"/hero.png" is a binary media file');
    });

    it("refuses a file changed twice, naming it", async () => {
      await expect(revisedPieceSourceProgram(
        runtime,
        {
          entry: "/main.tsx",
          files: [{ name: "/main.tsx", contents: entryReading() }],
        },
        [
          { name: "/main.tsx", contents: entryReading() },
          { name: "/main.tsx", contents: entryReading() },
        ],
      )).rejects.toThrow('"/main.tsx" is changed more than once');
    });

    it("refuses a piece that holds no authored source", async () => {
      await expect(revisedPieceSourceProgram(runtime, { files: [] }, []))
        .rejects.toThrow("holds no authored source");
    });

    it("refuses a name that is not grounded and normalized, naming it", async () => {
      for (const name of ["main.tsx", "/a/./main.tsx", "/a//main.tsx"]) {
        await expect(revisedPieceSourceProgram(
          runtime,
          {
            entry: "/main.tsx",
            files: [{ name: "/main.tsx", contents: entryReading() }],
          },
          [{ name, contents: entryReading() }],
        )).rejects.toThrow(`"${name}" is not a source file name`);
      }
    });
  });
});
