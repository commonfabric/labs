import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { benchKey } from "../dashboard/bench-report.ts";
import { pageBenches } from "./add-page-benchmarks.ts";

describe("add-page-benchmarks", () => {
  const timing = { minMs: 1, avgMs: 2.5, p75Ms: 3, maxMs: 4 };
  const record = {
    times: {
      counter: {
        first: timing,
        open: timing,
        presses: { "+ Increment": { first: timing, last: timing } },
      },
    },
  };

  describe("pageBenches()", () => {
    it("returns the times in nanoseconds", () => {
      const [first] = pageBenches(record);
      expect(first.results).toEqual([{
        ok: {
          min: 1e6,
          avg: 2.5e6,
          p75: 3e6,
          p99: 4e6,
          p995: 4e6,
          p999: 4e6,
          max: 4e6,
        },
      }]);
    });

    it("files each time under a key that the dashboard's history holds", () => {
      const file = "runtime/client/scripts/bench-pages.ts > pages/";
      expect(pageBenches(record).map(benchKey)).toEqual([
        "open counter, server just started",
        "open counter",
        'press "+ Increment" in counter, first change',
        'press "+ Increment" in counter, last change',
      ].map((name) => file + name));
    });

    it("throws when a time is missing", () => {
      const { open: _, ...counter } = record.times.counter;
      expect(() => pageBenches({ times: { counter } })).toThrow("open");
    });
  });
});
