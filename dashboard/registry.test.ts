import { expect } from "@std/expect";

import { ARRANGEMENTS, TILES } from "./registry.ts";
import { type Ctx, runSourceKey } from "./types.ts";
import { describe, it } from "@commonfabric/test-support/test";

const context: Ctx = {
  runs: () => Promise.resolve([]),
  runsFor: () => Promise.resolve([]),
  env: () => undefined,
};

describe("registry", () => {
  it("registers tiles in dashboard display order", () => {
    expect(TILES.map((tile) => tile.label)).toEqual([
      "ci",
      "labs ci trust",
      "cfs ci trust",
      "weaver ci trust",
      "key benchmarks",
      "labs ci duration",
      "cfs ci duration",
      "weaver ci duration",
      "all benchmarks",
      "labs flakes",
      "cfs flakes",
      "github spend",
      "production",
      "labs selection",
      "cfs selection",
      "cloud spend",
      "prod errors",
      "labs coverage debt",
      "cfs coverage debt",
      "model spend",
      "router usage",
      "onboarding",
      "dau",
      "github users",
      "discord online",
      "your metric here",
      "recent commits",
    ]);
  });

  const labels = (arrangement: typeof ARRANGEMENTS[number]) =>
    arrangement.map((row) => row.map((tile) => tile.label));

  it("places every tile the dashboard shows once in each arrangement", () => {
    const shown = TILES.filter((tile) => !tile.page).map((tile) => tile.label);
    const spare = "your metric here";
    const measuring = shown.filter((label) => label !== spare);
    expect(ARRANGEMENTS.length).toBeGreaterThan(1);
    for (const arrangement of ARRANGEMENTS.map(labels)) {
      const across = arrangement[0].length;
      for (const row of arrangement) expect(row.length).toBe(across);
      // Only the placeholder fills the cells to spare.
      expect(arrangement.flat().filter((label) => label !== spare).sort())
        .toEqual(measuring.toSorted());
    }
    expect(ARRANGEMENTS.map(labels).flat(2)).toContain(spare);
    // The page starts four across, in the order it lists the tiles.
    expect(labels(ARRANGEMENTS[0]).flat().filter((label) => label !== spare))
      .toEqual(measuring);
  });

  it("keeps related tiles in an unbroken line in every arrangement", () => {
    // Each line runs left to right or top to bottom, in this order.
    const repositoryLines = [
      ...["labs", "cfs"].map((repo) => [
        `${repo} ci trust`,
        `${repo} ci duration`,
        `${repo} flakes`,
        `${repo} selection`,
        `${repo} coverage debt`,
      ]),
      ["weaver ci trust", "weaver ci duration"],
    ];
    const lines = [
      ["labs ci trust", "cfs ci trust", "weaver ci trust"],
      ["labs ci duration", "cfs ci duration", "weaver ci duration"],
      ["labs flakes", "cfs flakes"],
      ["labs selection", "cfs selection"],
      ["labs coverage debt", "cfs coverage debt"],
      ...repositoryLines,
      ["key benchmarks", "all benchmarks"],
      ["github spend", "cloud spend", "model spend"],
      ["production", "prod errors", "router usage"],
      ["onboarding", "dau", "github users", "discord online"],
    ];
    const brokenLines = (arrangement: string[][]) => {
      const at = (label: string) => {
        const row = arrangement.findIndex((cells) => cells.includes(label));
        return [row, arrangement[row].indexOf(label)];
      };
      return lines.filter((line) => {
        const cells = line.map(at);
        const steps = cells.slice(1).map(([row, column], index) =>
          `${row - cells[index][0]},${column - cells[index][1]}`
        );
        return !steps.every((step) => step === steps[0]) ||
          !["0,1", "1,0"].includes(steps[0]);
      });
    };
    // A single column cannot keep each kind of tile across the repositories
    // together and each repository's tiles together too. It keeps the kinds.
    for (const arrangement of ARRANGEMENTS.map(labels)) {
      expect(brokenLines(arrangement)).toEqual(
        arrangement[0].length === 1 ? repositoryLines : [],
      );
    }
    // Four across, read row by row into one column, breaks lines a column
    // can keep, such as the benchmarks.
    expect(
      brokenLines(labels(ARRANGEMENTS[0]).flat().map((label) => [label])),
    ).toContainEqual(["key benchmarks", "all benchmarks"]);
  });

  it("collects every tile reading a workflow's runs together", () => {
    // The scheduler collects a snapshot's due tiles from it and publishes them
    // together, and a tile is due once per its own interval. Tiles sharing a
    // snapshot on different intervals would show different moments of it.
    const intervals = new Map<string, Set<number>>();
    for (const tile of TILES) {
      for (const source of tile.runSources ?? []) {
        const key = runSourceKey(source);
        intervals.set(key, (intervals.get(key) ?? new Set()).add(tile.intervalMs));
      }
    }
    for (const held of intervals.values()) expect(held.size).toBe(1);

    // The ci tile's main builds are the ones the ci trust tiles read.
    const sources = (label: string) =>
      TILES.find((tile) => tile.label === label)?.runSources ?? [];
    expect(sources("ci")).toEqual([
      ...sources("labs ci trust"),
      ...sources("cfs ci trust"),
    ]);
  });

  it("links both benchmark tiles when credentials are unavailable", async () => {
    for (const [label, href] of [
      ["all benchmarks", "/bench?view=runtime&repo=labs"],
      ["key benchmarks", "/bench?view=runtime&repo=labs&key=1"],
    ]) {
      const tile = TILES.find((tile) => tile.label === label);
      expect(await tile?.collect(context)).toMatchObject({
        status: "unknown",
        value: "—",
        sub: "set GH_TOKEN",
        href,
      });
    }
  });
});
