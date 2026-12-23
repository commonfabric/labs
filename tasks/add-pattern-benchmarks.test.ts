import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { benchKey } from "../dashboard/bench-report.ts";
import { patternBenches } from "./add-pattern-benchmarks.ts";

describe("add-pattern-benchmarks", () => {
  const timing = { minMs: 1, avgMs: 2.5, p75Ms: 3, maxMs: 4 };
  const steps = { compile: timing, check: timing, install: timing };
  const small = { entry: "apps/bookmarks/main.tsx", ...steps };
  const large = { entry: "system/fabrichat/main.tsx", ...steps };

  describe("patternBenches()", () => {
    it("returns the timings in nanoseconds", () => {
      const [first] = patternBenches({ patterns: { small, large } });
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

    it("files each timing under a key that the dashboard's history holds", () => {
      const file = "runtime/client/scripts/bench-patterns.ts > patterns/";
      expect(patternBenches({ patterns: { small, large } }).map(benchKey))
        .toEqual([
          "compile a small pattern, apps/bookmarks/main.tsx",
          "check a small pattern, apps/bookmarks/main.tsx",
          "install a small pattern, apps/bookmarks/main.tsx",
          "compile a large pattern, system/fabrichat/main.tsx",
          "check a large pattern, system/fabrichat/main.tsx",
          "install a large pattern, system/fabrichat/main.tsx",
        ].map((name) => file + name));
    });

    it("throws when a timing is missing", () => {
      const { install: _, ...rest } = large;
      expect(() => patternBenches({ patterns: { small, large: rest } }))
        .toThrow("install");
    });
  });
});
