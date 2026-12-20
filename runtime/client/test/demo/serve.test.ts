import { expect } from "@std/expect";
import { join } from "@std/path";

import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { sharedBuild } from "../../demo/serve.ts";

const readOnly =
  Deno.permissions.querySync({ name: "write" }).state !== "granted";

describe("serve", () => {
  describe("sharedBuild()", { ignore: readOnly }, () => {
    let root: string;
    let routes: { dir: string }[];

    beforeEach(async () => {
      root = await Deno.makeTempDir();
      routes = ["a", "b"].map((name) => ({ dir: join(root, name) }));
      for (const { dir } of routes) {
        const assets = join(dir, "public");
        await Deno.mkdir(assets, { recursive: true });
        const files = [
          "commonfabric_core_wasm.wasm",
          "index.html",
          "main.js",
          "worker.js",
        ];
        for (const name of files) {
          await Deno.writeTextFile(join(assets, name), name);
        }
      }
    });

    afterEach(() => Deno.remove(root, { recursive: true }));

    it("accepts four or five files when all routes agree on the map", async () => {
      expect((await sharedBuild(routes))[3]).toBeUndefined();
      const map = new TextEncoder().encode("export {}");
      await Deno.writeFile(join(routes[0].dir, "public", "map.js"), map);
      await expect(sharedBuild(routes)).rejects.toThrow("same browser assets");
      await Deno.writeFile(join(routes[1].dir, "public", "map.js"), map);
      expect((await sharedBuild(routes))[3]).toEqual(map);
    });

    it("propagates map read errors other than a missing file", async () => {
      await Deno.mkdir(join(routes[0].dir, "public", "map.js"));
      await expect(sharedBuild(routes)).rejects.toThrow(
        Deno.errors.IsADirectory,
      );
    });

    it("requires the worker even when the map is absent", async () => {
      await Deno.remove(join(routes[0].dir, "public", "worker.js"));
      await expect(sharedBuild(routes)).rejects.toThrow(Deno.errors.NotFound);
    });
  });
});
