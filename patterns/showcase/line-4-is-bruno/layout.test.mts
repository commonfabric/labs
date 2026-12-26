import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { columnsStyle, droppedOn } from "./layout.ts";

describe("columnsStyle()", () => {
  it("has a column for each week that begins in the season", () => {
    expect(columnsStyle("season", 3, 2026)).toContain("repeat(13, 1fr)");
    expect(columnsStyle("season", 6, 2026)).toContain("repeat(14, 1fr)");
    expect(columnsStyle("season", 9, 2026)).toContain("repeat(14, 1fr)");
  });

  it("keeps every column of a season one week wide", () => {
    const width = (month: number) =>
      Number(/;width:([\d.]+)%/.exec(columnsStyle("season", month, 2026))?.[1]);
    expect(width(6) / 14).toBeCloseTo(width(3) / 13, 3);
  });
});

describe("droppedOn()", () => {
  it("returns a day of the week that begins on September 30", () => {
    expect(droppedOn("2026-07-01", 13, "season", 6, 2026)).toBe("2026-09-30");
  });

  it("returns nothing for a week that begins after the season", () => {
    expect(droppedOn("2026-04-01", 13, "season", 3, 2026)).toBe("");
  });
});
