import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import baseline from "../bench/topics-timing-baseline.json" with {
  type: "json",
};
import { topicsBenchmark, topicsRun } from "./bench-topics-guard.ts";

describe("bench-topics-guard", () => {
  const actions = [
    "cold",
    "openWarm",
    "reload",
    "switchCold",
    "switchNext",
    "search",
  ];
  const key = "28ms-15mbps.topics.scale.4800.";
  const record = {
    snapshot: { generated: "a" },
    browser: Object.fromEntries(
      [...actions, "file"].map((action, i) => [
        key + action,
        { medianMs: 100 + i, payloadBytes: 1000 + i },
      ]),
    ),
  };

  describe("topicsRun()", () => {
    it("returns the board and each compared action's time and bytes", () => {
      expect(topicsRun(record)).toEqual({
        data: "a",
        values: Object.fromEntries(
          actions.map((
            action,
            i,
          ) => [action, { ms: 100 + i, bytes: 1000 + i }]),
        ),
      });
    });

    it("throws when an action is missing", () => {
      const { [key + "cold"]: _, ...browser } = record.browser;
      expect(() => topicsRun({ ...record, browser }))
        .toThrow("Missing timing " + key + "cold");
    });
  });

  describe("the baseline", () => {
    it("gives limits of their own only to actions that are compared", () => {
      expect(actions).toEqual(
        expect.arrayContaining(Object.keys(baseline.actionBytesLimitPercent)),
      );
    });
  });

  describe("topicsBenchmark()", () => {
    it("compares the lowest value of each version's two runs", () => {
      const { order } = topicsBenchmark({ ms: 5, bytes: 2 }, 5);
      if ("rounds" in order) throw new Error("The versions run together");
      expect(order.baselineTurns.filter((baseline) => baseline))
        .toHaveLength(2);
      expect(order.baselineTurns).toHaveLength(4);
      expect(order.combine([1100, 1000])).toBe(1000);
    });
  });
});
