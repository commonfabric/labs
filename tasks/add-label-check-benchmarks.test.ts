import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { benchKey } from "../dashboard/bench-report.ts";
import { labelCheckBenches } from "./add-label-check-benchmarks.ts";

describe("add-label-check-benchmarks", () => {
  const figures = [10, 100, 1000].map((size) => ({
    kind: "figure",
    workload: "labels",
    operation: "commit",
    arm: "rows",
    size,
    rows_checked: 1000,
    min_ms: 1,
    mean_ms: 2.5,
    p75_ms: 3,
    p99_ms: 4,
    max_ms: size,
  }));

  const output = (records: object[]) =>
    records.map((record) => JSON.stringify(record) + "\n").join("");

  describe("labelCheckBenches()", () => {
    it("returns the timing of each number of labels in nanoseconds", () => {
      const benches = labelCheckBenches(output(figures));
      expect(benches.map(({ results }) => results)).toEqual(
        [10, 100, 1000].map((size) => [{
          ok: {
            min: 1e6,
            avg: 2.5e6,
            p75: 3e6,
            p99: 4e6,
            p995: size * 1e6,
            p999: size * 1e6,
            max: size * 1e6,
          },
        }]),
      );
    });

    it("gives each number of labels its own chart", () => {
      const file = "runtime/core/workloads/document_control/harness/labels.rs" +
        " > information-flow check/";
      expect(labelCheckBenches(output(figures)).map(benchKey)).toEqual([
        "check a commit that reads 1000 rows, 10 different labels",
        "check a commit that reads 1000 rows, 100 different labels",
        "check a commit that reads 1000 rows, 1000 different labels",
      ].map((name) => file + name));
    });

    it("throws when a number of labels was not timed", () => {
      expect(() => labelCheckBenches(output(figures.slice(1)))).toThrow(
        'Expected one figure for "check a commit that reads 1000 rows, ' +
          '10 different labels", found 0',
      );
    });

    it("throws when a commit read another number of rows", () => {
      const fewer = figures.map((figure) => ({ ...figure, rows_checked: 500 }));
      expect(() => labelCheckBenches(output(fewer))).toThrow("found 0");
    });
  });
});
