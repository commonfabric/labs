import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { benchKey } from "../dashboard/bench-report.ts";
import { visitSteps } from "../runtime/client/scripts/bench-first-visit.ts";
import { firstVisitBenches } from "./add-first-visit-benchmarks.ts";

describe("add-first-visit-benchmarks", () => {
  const record = {
    data: "visit-a",
    connection: { rtt: 28, mbps: 15 },
    times: Object.fromEntries(
      visitSteps.map((step, i) => [step, [{ ms: i + 1, bytes: 10 }]]),
    ),
  };

  describe("firstVisitBenches()", () => {
    it("returns the time of every step, in nanoseconds", () => {
      const times = firstVisitBenches(record).map(({ results }) =>
        results[0].ok?.avg
      );
      expect(times).toEqual(visitSteps.map((_, i) => (i + 1) * 1e6));
    });

    it("files each time under a distinct key with its data and connection", () => {
      const keys = firstVisitBenches(record).map(benchKey);
      expect(new Set(keys).size).toBe(visitSteps.length);
      expect(keys[0]).toBe(
        "runtime/client/scripts/bench-first-visit.ts > first visit/" +
          "open the site in an empty browser " +
          "(visit-a, 28 ms round trip, 15 Mbit/s)",
      );
    });

    it("throws when a time is missing", () => {
      const { home: _, ...times } = record.times;
      expect(() => firstVisitBenches({ ...record, times }))
        .toThrow("Missing timing home");
    });
  });
});
