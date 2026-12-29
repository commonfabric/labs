import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { benchKey } from "../dashboard/bench-report.ts";
import { appBenches } from "./add-app-benchmarks.ts";

describe("add-app-benchmarks", () => {
  const samples = [4, 1, 2, 3].map((ms) => ({ ms, bytes: 10 }));
  const app = {
    open: samples,
    reload: samples,
    author: samples,
    other: samples,
  };
  const record = {
    data: "apps-a",
    connection: { rtt: 28, mbps: 15 },
    times: { fabrichat: app, lunchPoll: app, home: app },
  };

  describe("appBenches()", () => {
    it("returns the times in nanoseconds", () => {
      const [first] = appBenches(record);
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
      const keys = appBenches(record).map(benchKey);
      expect(keys).toHaveLength(12);
      expect(new Set(keys).size).toBe(12);
      expect(keys[0]).toBe(
        "runtime/client/scripts/bench-apps.ts > apps/" +
          "open FabriChat, first visit on a device " +
          "(apps-a, 28 ms round trip, 15 Mbit/s)",
      );
    });

    it("throws when a time is missing", () => {
      const { reload: _, ...rest } = app;
      const times = { ...record.times, home: rest };
      expect(() => appBenches({ ...record, times }))
        .toThrow("Missing timing home.reload");
    });
  });
});
