import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import baseline from "../bench/topics-timing-baseline.json" with {
  type: "json",
};
import { topicsBenchmark, topicsRun } from "./bench-topics-guard.ts";

describe("bench-topics-guard", () => {
  const pages = {
    test: ["cold", "openWarm", "reload", "switchCold", "switchNext", "search"],
    web: ["shellFirst", "shellOpen", "shellQuiet", "shellSwitch"],
  };
  const names = ["test", "web"] as const;
  const key = "28ms-15mbps.topics.scale.4800.";
  const timings = [...pages.test, ...pages.web, "file"].map((action, i) =>
    [action, { ms: 100 + i, bytes: 1000 + i }] as const
  );
  const record = {
    snapshot: { generated: "a" },
    browser: Object.fromEntries(
      timings.map(([action, { ms, bytes }]) => [
        key + action,
        { medianMs: ms, payloadBytes: bytes },
      ]),
    ),
  };

  describe("topicsRun()", () => {
    for (const page of names) {
      it(`returns the board and the ${page} page's times and bytes`, () => {
        expect(topicsRun(page, record)).toEqual({
          data: "a",
          values: Object.fromEntries(
            timings.filter(([action]) => pages[page].includes(action)),
          ),
        });
      });
    }

    it("throws when an action is missing", () => {
      const { [key + "cold"]: _, ...browser } = record.browser;
      expect(() => topicsRun("test", { ...record, browser }))
        .toThrow("Missing timing " + key + "cold");
    });
  });

  describe("the baseline", () => {
    for (const page of names) {
      it(`gives limits of their own only to actions of the ${page} page`, () => {
        expect(pages[page]).toEqual(
          expect.arrayContaining(
            Object.keys(baseline.actionBytesLimitPercent[page]),
          ),
        );
      });
    }
  });

  describe("topicsBenchmark()", () => {
    it("compares the lowest value of each version's two runs", () => {
      const { order } = topicsBenchmark("test", { ms: 5, bytes: 2 }, 5);
      if ("rounds" in order) throw new Error("The versions run together");
      expect(order.baselineTurns.filter((baseline) => baseline))
        .toHaveLength(2);
      expect(order.baselineTurns).toHaveLength(4);
      expect(order.combine([1100, 1000])).toBe(1000);
    });
  });
});
