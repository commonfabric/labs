import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { benchKey } from "../dashboard/bench-report.ts";
import { writerBenches } from "./add-writer-benchmarks.ts";

describe("add-writer-benchmarks", () => {
  describe("writerBenches()", () => {
    const samples = [4, 1, 2, 3].map((ms) => ({ ms, bytes: 10 }));
    const record = {
      data: "writers-a",
      connection: { rtt: 28, mbps: 15 },
      steady: { notes: 20, editsPerSecond: 60 },
      times: {
        votes: { saved: samples, seen: samples },
        messages: { sent: samples, seen: samples },
        edits: { saved: samples, seen: samples },
      },
    };

    it("returns the times in nanoseconds", () => {
      const [first] = writerBenches(record);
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
      const keys = writerBenches(record).map(benchKey);
      expect(new Set(keys).size).toBe(6);
      expect(keys[0]).toBe(
        "runtime/client/scripts/bench-writers.ts > several writers/" +
          "ten people cast 100 votes at once in Lunch Poll, all saved " +
          "(writers-a, 28 ms round trip, 15 Mbit/s)",
      );
      expect(keys[4]).toBe(
        "runtime/client/scripts/bench-writers.ts > several writers/" +
          "save an edit while people steadily edit shared notes " +
          "(writers-a, 60 edits a second in 20 notes)",
      );
    });

    it("throws when a time is missing", () => {
      const times = { ...record.times, messages: { sent: samples } };
      expect(() => writerBenches({ ...record, times }))
        .toThrow("Missing timing messages.seen");
    });
  });
});
