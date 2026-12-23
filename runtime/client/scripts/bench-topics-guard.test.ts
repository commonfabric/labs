import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  checkEnvironment,
  compareRuns,
  type Run,
  table,
} from "./bench-topics-guard.ts";

describe("bench-topics-guard", () => {
  /** A run in which each action takes the given time. */
  function timed(
    cold: number,
    search = 100,
    generated = "a",
    payloadBytes = 1000,
  ): Run {
    const key = "28ms-15mbps.topics.scale.4800.";
    return {
      gitSha: "0".repeat(40),
      snapshot: { generated },
      browser: {
        [key + "cold"]: { medianMs: cold, payloadBytes },
        [key + "reload"]: { medianMs: 300, payloadBytes },
        [key + "switchCold"]: { medianMs: 200, payloadBytes },
        [key + "switchNext"]: { medianMs: 100, payloadBytes },
        [key + "search"]: { medianMs: search, payloadBytes },
      },
    };
  }

  const limits = { ms: 15, bytes: 2 };

  describe("checkEnvironment()", () => {
    it("throws for a variable that makes both versions share programs", () => {
      for (const name of ["CF_RELEASE_DIR", "CF_TEST_BIN_DIR"]) {
        expect(() => checkEnvironment(["HOME", name])).toThrow(name);
      }
    });

    it("accepts other variables", () => {
      expect(() => checkEnvironment(["HOME", "CARGO_TARGET_DIR"])).not
        .toThrow();
    });
  });

  describe("compareRuns()", () => {
    it("returns the change between the fastest runs of each version", () => {
      const [cold] = compareRuns(
        [timed(1000), timed(1100)],
        [timed(1900), timed(1100)],
        limits,
      );
      expect(cold.action).toBe("cold");
      expect(cold.ms).toMatchObject({ before: 1000, after: 1100, over: false });
      expect(cold.ms.percent).toBeCloseTo(10);
    });

    it("takes the lowest bytes from any run of a version", () => {
      const [cold] = compareRuns(
        [timed(1000, 100, "a", 1010), timed(1100, 100, "a", 1000)],
        [timed(1000, 100, "a", 1015)],
        limits,
      );
      expect(cold.bytes).toMatchObject({ before: 1000, after: 1015 });
    });

    it("marks only the actions that slowed by more than the limit", () => {
      const slower = (after: Run) =>
        compareRuns([timed(1000)], [after], { ms: 25, bytes: 2 })
          .filter((c) => c.ms.over)
          .map((c) => c.action);
      expect(slower(timed(1250))).toEqual([]);
      expect(slower(timed(1251))).toEqual(["cold"]);
      expect(slower(timed(500, 126))).toEqual(["search"]);
    });

    it("holds socket bytes to their own limit", () => {
      const over = (bytes: number) =>
        compareRuns([timed(1000)], [timed(1000, 100, "a", bytes)], limits)
          .map((c) => [c.ms.over, c.bytes.over]);
      expect(over(1020)).toEqual(Array(5).fill([false, false]));
      expect(over(1021)).toEqual(Array(5).fill([false, true]));
    });

    it("throws when the versions generate different boards", () => {
      expect(() => compareRuns([timed(1)], [timed(1, 100, "b")], limits))
        .toThrow("Move the baseline");
    });

    it("throws when a version has no runs or lacks a timing", () => {
      expect(() => compareRuns([], [timed(1)], limits)).toThrow("Missing runs");
      expect(() =>
        compareRuns([timed(1)], [{ ...timed(1), browser: {} }], limits)
      )
        .toThrow("Missing timing 28ms-15mbps.topics.scale.4800.cold");
    });
  });

  describe("table()", () => {
    it("returns two rows for each action and names those over the limit", () => {
      const text = table(compareRuns([timed(1000)], [timed(1200, 90)], limits));
      expect(text).toContain("| 1000 ms | 1200 ms | +20.0% (over the limit) |");
      expect(text).toContain("| Search | 100 ms | 90 ms | -10.0% |");
      expect(text).toContain(
        "| Search, socket bytes | 1000 B | 1000 B | +0.0% |",
      );
      expect(text.split("\n")).toHaveLength(12);
    });
  });
});
