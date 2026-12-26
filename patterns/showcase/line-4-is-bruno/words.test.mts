import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import type { Stop } from "./state.ts";
import { closedDays } from "./words.ts";

function stop(date: string, closed?: string): Stop {
  return {
    line: 1,
    date,
    name: "Stop",
    note: "",
    level: 5,
    side: "above",
    meets: "none",
    closed,
  };
}

describe("closedDays()", () => {
  it("counts the days between two stops", () => {
    const stops = [stop("2026-02-02"), stop("2026-02-05", "")];
    expect(closedDays(stops, 2026)).toBe(2);
  });

  it("gives each year its own days of a time over New Year", () => {
    const stops = [stop("2026-12-21"), stop("2027-01-06", "")];
    expect(closedDays(stops, 2026)).toBe(10);
    expect(closedDays(stops, 2027)).toBe(5);
    expect(closedDays(stops, 2028)).toBe(0);
  });

  it("counts nothing before the first stop of a line", () => {
    expect(closedDays([stop("2026-02-05", "")], 2026)).toBe(0);
  });
});
