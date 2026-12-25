import { expect } from "@std/expect";
import { ensureDir } from "@std/fs";
import * as path from "@std/path";

import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { removeDirectory } from "@commonfabric/test-support/remove-directory";

import { fileReaders } from "./file-reads.ts";

describe("fileReaders()", () => {
  let root: string;

  beforeEach(async () => {
    root = await Deno.makeTempDir();
  });

  afterEach(async () => {
    await removeDirectory(root);
  });

  /** Writes `source` as one module, and says whether it names `file`. */
  async function names(
    source: string,
    file: string,
    module = "runtime/client/test/a.test.ts",
  ): Promise<boolean> {
    const at = path.join(root, module);
    await ensureDir(path.dirname(at));
    await Deno.writeTextFile(at, source);
    return fileReaders(root)(file, [module]).length === 1;
  }

  it("finds a file named relative to the module or to the root", async () => {
    const file = "runtime/client/vectors/frames.json";
    for (
      const source of [
        'new URL("../vectors/frames.json", import.meta.url)',
        "new URL('../vectors/frames.json', import.meta.url)",
        'Deno.readTextFile("runtime/client/vectors/frames.json")',
        'const ROOT = path.join(import.meta.dirname!, "../../..");\n' +
        'path.join(ROOT, "runtime/client/vectors/frames.json")',
      ]
    ) {
      expect(await names(source, file)).toBe(true);
      expect(await names(source, "runtime/client/vectors/other.json")).toBe(
        false,
      );
    }
  });

  it("finds every file below a directory that is named", async () => {
    const file = "runtime/client/vectors/deep/frames.json";
    expect(
      await names(
        'path.join(import.meta.dirname!, "..", "vectors", name)',
        file,
      ),
    ).toBe(true);
    expect(await names('new URL("../vectors/", import.meta.url)', file))
      .toBe(true);
    expect(await names("new URL(`../vectors/${name}`, import.meta.url)", file))
      .toBe(true);
  });

  it("finds nothing below a directory that is too wide to say what is read", async () => {
    const file = "runtime/client/vectors/frames.json";
    // The module is in it.
    expect(await names('"runtime/client"', file)).toBe(false);
    // It is at the root.
    expect(await names('"runtime"', file, "tasks/a.test.ts")).toBe(false);
    // It is a package.
    expect(await names('"runtime/client"', file, "tasks/a.test.ts")).toBe(true);
    await Deno.writeTextFile(path.join(root, "runtime/client/deno.json"), "{}");
    expect(await names('"runtime/client"', file, "tasks/a.test.ts")).toBe(
      false,
    );
    expect(await names('"runtime/client", "vectors"', file, "tasks/a.test.ts"))
      .toBe(true);
  });

  it("leaves out the file itself, a module that is gone, and what is no path", async () => {
    const file = "tasks/a.test.ts";
    expect(await names('"tasks/a.test.ts"', file, file)).toBe(false);
    expect(fileReaders(root)("tasks/x.json", ["tasks/gone.ts"])).toEqual([]);
    expect(await names('"see tasks/x.json for it"', "tasks/x.json", file))
      .toBe(false);
  });
});
