import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { compareRuns, type Run, table } from "./bench-topics-guard.ts";

describe("bench-topics-guard", () => {
  /** A run in which each action takes the given time. */
  function timed(cold: number, search = 100, generated = "a"): Run {
    const key = "28ms-15mbps.topics.scale.4800.";
    return {
      gitSha: "0".repeat(40),
      snapshot: { generated },
      browser: {
        [key + "cold"]: { medianMs: cold },
        [key + "switchCold"]: { medianMs: 200 },
        [key + "switchNext"]: { medianMs: 100 },
        [key + "search"]: { medianMs: search },
      },
    };
  }

  describe("compareRuns()", () => {
    it("returns the change between the fastest runs of each version", () => {
      const [cold] = compareRuns(
        [timed(1000), timed(1100)],
        [timed(1900), timed(1100)],
        15,
      );
      expect(cold).toMatchObject({
        action: "cold",
        before: 1000,
        after: 1100,
        slower: false,
      });
      expect(cold.percent).toBeCloseTo(10);
    });

    it("marks only the actions that slowed by more than the limit", () => {
      const slower = (after: Run) =>
        compareRuns([timed(1000)], [after], 25).filter((c) => c.slower)
          .map((c) => c.action);
      expect(slower(timed(1250))).toEqual([]);
      expect(slower(timed(1251))).toEqual(["cold"]);
      expect(slower(timed(500, 126))).toEqual(["search"]);
    });

    it("throws when the versions generate different boards", () => {
      expect(() => compareRuns([timed(1)], [timed(1, 100, "b")], 15))
        .toThrow("Move the baseline");
    });

    it("throws when a version has no runs or lacks a timing", () => {
      expect(() => compareRuns([], [timed(1)], 15)).toThrow("Missing runs");
      expect(() => compareRuns([timed(1)], [{ ...timed(1), browser: {} }], 15))
        .toThrow("Missing timing 28ms-15mbps.topics.scale.4800.cold");
    });
  });

  describe("table()", () => {
    it("returns a row for each action and names those over the limit", () => {
      const text = table(compareRuns([timed(1000)], [timed(1200, 90)], 15));
      expect(text).toContain("| 1000 ms | 1200 ms | +20.0% (over the limit) |");
      expect(text).toContain("| Search | 100 ms | 90 ms | -10.0% |");
      expect(text.split("\n")).toHaveLength(6);
    });
  });
});
