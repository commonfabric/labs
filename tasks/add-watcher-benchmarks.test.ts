import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { benchKey } from "../dashboard/bench-report.ts";
import { watcherBenches } from "./add-watcher-benchmarks.ts";

describe("add-watcher-benchmarks", () => {
  describe("watcherBenches()", () => {
    const samples = [4, 1, 2, 3].map((ms) => ({ ms, bytes: 10 }));
    const record = {
      data: "watchers-a",
      iterations: 4,
      times: [10, 60].map((watchers) => ({
        watchers,
        saved: samples,
        seen: samples,
      })),
    };

    it("returns the times in nanoseconds", () => {
      const [first] = watcherBenches(record);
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

    it("files each time under a distinct key with its watchers and data", () => {
      const file = "runtime/client/scripts/bench-watchers.ts > many watchers/";
      expect(watcherBenches(record).map(benchKey)).toEqual([
        "save an edit of a shared note, 10 watchers (watchers-a)",
        "show an edit of a shared note to everybody, 10 watchers (watchers-a)",
        "save an edit of a shared note, 60 watchers (watchers-a)",
        "show an edit of a shared note to everybody, 60 watchers (watchers-a)",
      ].map((name) => file + name));
    });

    it("throws when a time is missing", () => {
      const times = [{ watchers: 10, saved: samples }];
      expect(() => watcherBenches({ ...record, times })).toThrow();
    });
  });
});
