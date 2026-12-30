import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { benchKey } from "../dashboard/bench-report.ts";
import { burstBenches, steadyBenches } from "./add-writer-benchmarks.ts";

describe("add-writer-benchmarks", () => {
  describe("burstBenches()", () => {
    const samples = [4, 1, 2, 3].map((ms) => ({ ms, bytes: 10 }));
    const record = {
      data: "writers-a",
      connection: { rtt: 28, mbps: 15 },
      times: {
        votes: { saved: samples, seen: samples },
        messages: { sent: samples, seen: samples },
      },
    };

    it("returns the times in nanoseconds", () => {
      const [first] = burstBenches(record);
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

    it("files each time under a distinct key with its data and connection", () => {
      const keys = burstBenches(record).map(benchKey);
      expect(new Set(keys).size).toBe(4);
      expect(keys[0]).toBe(
        "runtime/client/scripts/bench-writers.ts > several writers/" +
          "ten people cast 100 votes at once in Lunch Poll, all saved " +
          "(writers-a, 28 ms round trip, 15 Mbit/s)",
      );
    });

    it("throws when a time is missing", () => {
      const times = { ...record.times, messages: { sent: samples } };
      expect(() => burstBenches({ ...record, times }))
        .toThrow("Missing timing messages.seen");
    });
  });

  describe("steadyBenches()", () => {
    const saved = { n: 9, min: 1, mean: 2, p50: 2, p75: 3, p99: 4, max: 5 };
    const record = {
      load: { people: 20, spaces: 2, editsPerSecond: 6, seconds: 1 },
      times: { saved, seen: { ...saved, mean: 2.5 } },
    };

    it("returns the times in nanoseconds under names with the load", () => {
      const benches = steadyBenches(record);
      expect(benches.map(({ results }) => results[0].ok?.avg))
        .toEqual([2e6, 2.5e6]);
      expect(benches.map(benchKey)).toEqual([
        "runtime/client/scripts/bench-steady-load.ts > several writers/" +
        "save an edit under a steady load " +
        "(6 edits a second, 2 notes, 20 people)",
        "runtime/client/scripts/bench-steady-load.ts > several writers/" +
        "see another person's edit under a steady load " +
        "(6 edits a second, 2 notes, 20 people)",
      ]);
    });

    it("throws when a time is missing", () => {
      const { mean: _, ...rest } = saved;
      expect(() => steadyBenches({ ...record, times: { saved, seen: rest } }))
        .toThrow();
    });
  });
});
