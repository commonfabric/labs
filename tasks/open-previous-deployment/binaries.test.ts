import { expect } from "@std/expect";

import { sha256 } from "@commonfabric/content-hash";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { binary, verified } from "./binaries.ts";

describe("binaries", () => {
  let folder: string;

  /** Writes a publication whose binary has the content `text`. */
  async function publish(text: string, digestOf = text) {
    const digest = sha256(new TextEncoder().encode(digestOf)).toHex();
    await Deno.writeTextFile(`${folder}/cf`, text);
    await Deno.writeTextFile(`${folder}/SHA256SUMS`, `${digest}  cf\n`);
    await Deno.writeTextFile(`${folder}/SOURCE_COMMIT`, "c0ffee\n");
  }

  beforeEach(async () => {
    folder = await Deno.makeTempDir();
  });

  afterEach(() => Deno.remove(folder, { recursive: true }));

  describe("verified()", () => {
    it("returns the binary of a complete publication", async () => {
      await publish("cake");
      const path = `${folder}/cf`;
      expect(await verified(folder, "c0ffee")).toEqual({
        path,
        commit: "c0ffee",
      });
      expect((await Deno.stat(path)).mode! & 0o777).toBe(0o755);
    });

    it("refuses a binary with another digest", async () => {
      await publish("cake", "pie");
      await expect(verified(folder, "c0ffee")).rejects.toThrow("digest");
    });

    it("refuses a binary of another commit", async () => {
      await publish("cake");
      await expect(verified(folder, "decaf")).rejects.toThrow("decaf");
    });
  });

  describe("binary()", () => {
    it("takes a path and the commit that is recorded beside it", async () => {
      await publish("cake");
      const found = await binary(`${folder}/cf`, "unused", folder);
      expect(found.commit).toBe("c0ffee");
      expect(found.path).toBe(await Deno.realPath(`${folder}/cf`));
    });

    it("takes a name without a slash as a file, if there is one", async () => {
      await publish("cake");
      const here = Deno.cwd();
      Deno.chdir(folder);
      try {
        const found = await binary("cf", "unused", folder);
        expect(found.path).toBe(await Deno.realPath("cf"));
      } finally {
        Deno.chdir(here);
      }
    });
  });
});
