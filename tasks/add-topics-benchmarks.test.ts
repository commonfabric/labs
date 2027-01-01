import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  CALIBRATION_FILE,
  KEY_BENCHMARKS,
  parseBenchmarkReport,
} from "../dashboard/bench-report.ts";
import { addTopicsBenches, topicsBenches } from "./add-topics-benchmarks.ts";

describe("add-topics-benchmarks", () => {
  const timing = { minMs: 1, avgMs: 2.5, p75Ms: 3, maxMs: 4 };
  const key = "28ms-15mbps.topics.scale.4800.";
  const record = {
    rttMs: 28,
    mbps: 15,
    snapshot: { generated: "board-a" },
    browser: {
      [key + "shellFirst"]: timing,
      [key + "shellOpen"]: timing,
      [key + "shellQuiet"]: timing,
      [key + "cold"]: timing,
      [key + "openWarm"]: timing,
      [key + "reload"]: timing,
      [key + "switchCold"]: timing,
      [key + "switchNext"]: timing,
      [key + "search"]: timing,
      [key + "shellSwitch"]: timing,
      [key + "shellSave"]: timing,
      [key + "commentNext.local"]: timing,
      [key + "commentThird.local"]: timing,
      [key + "saveAlone"]: timing,
    },
  };

  /** A report that carries the measurements named by `keys`. */
  function report(keys: readonly string[]): string {
    return JSON.stringify({
      version: 1,
      cpu: "AMD EPYC 9V74",
      benches: keys.map((key) => {
        const [origin, name] = key.split(" > ");
        return {
          origin: "file:///labs/" + origin,
          group: null,
          name,
          results: [{ ok: { avg: 1 } }],
        };
      }),
    });
  }
  const readable = [...KEY_BENCHMARKS, CALIBRATION_FILE + " > a"];

  describe("topicsBenches()", () => {
    it("throws when the record lacks a timing", () => {
      expect(() => topicsBenches({ ...record, browser: {} }, 4800))
        .toThrow("Missing timing " + key + "shellFirst");
    });

    it("names the simulated connection only for a timing that uses it", () => {
      const names = topicsBenches(record, 4800).map(({ name }) => name);
      expect(names).toContain(
        "save a comment in the web page " +
          "(4800 topics like board-a, 28 ms round trip, 15 Mbit/s)",
      );
      expect(names).toContain(
        "save a comment without a page " +
          "(4800 topics like board-a, no network delay)",
      );
    });
  });

  describe("addTopicsBenches()", () => {
    it("adds the last record's timings in nanoseconds under the client's file", () => {
      const older = { ...record, rttMs: 1 };
      const history = [older, record].map((r) => JSON.stringify(r) + "\n");
      const { metrics } = parseBenchmarkReport(
        addTopicsBenches(history.join(""), report(readable), 4800),
      );
      expect(metrics.size).toBe(readable.length + 14);
      expect(
        metrics.get(
          "runtime/client/scripts/bench-demos.ts > " +
            "topics page/open the largest topic in the list " +
            "(4800 topics like board-a, 28 ms round trip, 15 Mbit/s)",
        ),
      ).toEqual({
        min: 1e6,
        avg: 2.5e6,
        p75: 3e6,
        p99: 4e6,
        p995: 4e6,
        p999: 4e6,
        max: 4e6,
      });
    });

    it("throws when the dashboard cannot read the report", () => {
      expect(() =>
        addTopicsBenches(JSON.stringify(record), report(KEY_BENCHMARKS), 4800)
      ).toThrow("machine-calibration");
    });
  });
});
