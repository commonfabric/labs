import { expect } from "@std/expect";
import { join } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";

import { CFS_DATASET, type CiDataset } from "../config.ts";
import { FlakyFixes } from "../flaky-fixes.ts";
import { makeTestSelectionSource } from "../test-selection-history.ts";
import type { Ctx, Tile } from "../types.ts";
import { makeTestFlakes } from "./test-flakes.ts";

const CTX: Ctx = {
  runs: () => Promise.resolve([]),
  runsFor: () => Promise.resolve([]),
  env: () => undefined,
};

/**
 * The flaky tests tile of `dataset` over a store holding nothing, and the
 * prefixes the store was listed under.
 */
function emptyTile(
  dataset: CiDataset,
  directory: string,
): { tile: Tile; prefixes: Set<string> } {
  const prefixes = new Set<string>();
  const source = makeTestSelectionSource(dataset, {
    cacheFile: join(directory, "selection.json"),
    fetchImpl: (input) => {
      prefixes.add(String(new URL(String(input)).searchParams.get("prefix")));
      return Promise.resolve(Response.json({}));
    },
  });
  const fixes = new FlakyFixes(dataset, {
    file: join(directory, "fixes.json"),
    contains: () => Promise.reject(new Error("not asked")),
  });
  return { tile: makeTestFlakes(dataset, { source, fixes }), prefixes };
}

/** The response of `tile`'s route at `path`. */
async function served(
  tile: Tile,
  path: string,
  init?: RequestInit,
): Promise<Response> {
  const route = tile.routes?.find((held) => held.path === path);
  if (route === undefined) throw new Error(`no route at ${path}`);
  const url = new URL(`http://dashboard${path}`);
  return await route.handler(new Request(url, init), url);
}

describe("test-flakes", () => {
  describe("makeTestFlakes()", () => {
    it("returns a tile reading the dataset's own area and serving under its own paths", async () => {
      const directory = await Deno.makeTempDir({ prefix: "flakes-tile-" });
      try {
        const { tile, prefixes } = emptyTile(CFS_DATASET, directory);
        expect(tile.label).toBe("cfs flakes");
        expect(tile.repo).toBe(CFS_DATASET.repo);
        expect(tile.routes?.map((route) => route.path)).toEqual([
          "/cfs/test-selection/flaky.json",
          "/cfs/test-selection/flaky/fixes",
        ]);
        expect(await tile.collect(CTX)).toMatchObject({
          status: "unknown",
          value: "—",
          sub: "no selection manifest yet",
        });
        expect([...prefixes]).toEqual(["cfs/test-selection/v1/"]);
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("serves an empty list naming the dataset's own marking path and repository", async () => {
      const directory = await Deno.makeTempDir({ prefix: "flakes-tile-" });
      try {
        const { tile } = emptyTile(CFS_DATASET, directory);
        const body = await (await served(
          tile,
          "/cfs/test-selection/flaky.json",
        )).json();
        expect(body).toMatchObject({ manifest: null, tests: [] });
        expect(body.marking).toContain(
          "PUT to /cfs/test-selection/flaky/fixes",
        );
        expect(body.marking).toContain(`on main of ${CFS_DATASET.repo}`);
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("refuses to mark a test while the dataset's area holds no manifest", async () => {
      const directory = await Deno.makeTempDir({ prefix: "flakes-tile-" });
      try {
        const { tile } = emptyTile(CFS_DATASET, directory);
        const response = await served(
          tile,
          "/cfs/test-selection/flaky/fixes",
          {
            method: "PUT",
            body: JSON.stringify({
              commit: "f".repeat(40),
              tests: [{ kind: "unit", member: "fs", name: "reads" }],
            }),
          },
        );
        expect(response.status).toBe(404);
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });
  });
});
