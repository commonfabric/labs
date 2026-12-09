import { expect } from "@std/expect";
import { stub } from "@std/testing/mock";

import { describe, it } from "@commonfabric/test-support/test";

import { CFS_DATASET, LABS_DATASET } from "../config.ts";
import { FlakyFixes } from "../flaky-fixes.ts";
import type { TestSelectionSource } from "../test-selection-history.ts";
import type { Ctx } from "../types.ts";
import { makeTestSelection, selectionTiles } from "./test-selection.ts";

const CTX: Ctx = {
  runs: () => Promise.resolve([]),
  runsFor: () => Promise.resolve([]),
  env: () => undefined,
};

const EMPTY: TestSelectionSource = {
  latest: () => Promise.resolve(undefined),
  history: () => Promise.resolve({ samples: [], errors: [] }),
};

describe("test-selection", () => {
  describe("makeTestSelection()", () => {
    it("returns a gray tile and a page saying so while the dataset's area is empty", async () => {
      const tile = makeTestSelection(CFS_DATASET, {
        source: EMPTY,
        fixes: new FlakyFixes(CFS_DATASET, {
          contains: () => Promise.reject(new Error("not asked")),
        }),
      });
      expect(tile.label).toBe("cfs selection");
      expect(tile.repo).toBe(CFS_DATASET.repo);
      expect(tile.collectActivity).toBeUndefined();
      expect(await tile.collect(CTX)).toEqual({
        status: "unknown",
        value: "—",
        sub: "no selection manifest yet",
      });
      expect(tile.routes?.map((route) => route.path)).toEqual([
        "/cfs/test-selection",
      ]);
      const [route] = tile.routes ?? [];
      const url = new URL("http://dashboard/cfs/test-selection");
      const page = await (await route.handler(new Request(url), url)).text();
      expect(page).toContain("<title>cfs test selection</title>");
      expect(page).toContain("No selection manifest has been published yet.");
      expect(page).toContain('href="/cfs/test-selection/flaky.json"');
      expect(page).not.toContain('href="/labs/test-selection/flaky.json"');
    });
  });

  describe("selectionTiles()", () => {
    it("returns labs' tiles under labs' own paths", () => {
      const { flakes, selection } = selectionTiles(LABS_DATASET);
      expect([flakes.label, selection.label]).toEqual([
        "labs flakes",
        "labs selection",
      ]);
      expect(
        [...flakes.routes ?? [], ...selection.routes ?? []].map((route) =>
          route.path
        ),
      ).toEqual([
        "/labs/test-selection/flaky.json",
        "/labs/test-selection/flaky/fixes",
        "/labs/test-selection",
      ]);
    });

    it("returns tiles with a running badge only for a repository with a publisher", () => {
      const labs = selectionTiles(LABS_DATASET);
      const cfs = selectionTiles(CFS_DATASET);
      expect(labs.flakes.collectActivity).toBeDefined();
      expect(labs.selection.collectActivity).toBe(labs.flakes.collectActivity);
      expect(cfs.flakes.collectActivity).toBeUndefined();
      expect(cfs.selection.collectActivity).toBeUndefined();
    });

    it("returns two tiles that list the dataset's manifests once between them", async () => {
      const listings: string[] = [];
      using _fetch = stub(globalThis, "fetch", (input) => {
        const url = new URL(String(input));
        listings.push(String(url.searchParams.get("prefix")));
        return Promise.resolve(Response.json({}));
      });
      const { flakes, selection } = selectionTiles(CFS_DATASET);
      const views = await Promise.all([
        flakes.collect(CTX),
        selection.collect(CTX),
      ]);
      expect(views.map((view) => view.sub)).toEqual([
        "no selection manifest yet",
        "no selection manifest yet",
      ]);
      expect(listings).toEqual(["cfs/test-selection/v1/"]);
    });
  });
});
