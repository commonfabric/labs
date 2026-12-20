import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { sampleCount, summarize } from "./report.ts";

describe("report", () => {
  it("defaults to an official run and accepts a smaller smoke run", () => {
    expect(sampleCount([])).toBe(300);
    expect(sampleCount(["--samples=3"])).toBe(3);
    expect(() => sampleCount(["--samples=0"])).toThrow();
    expect(() => sampleCount(["--samples=3", "--samples=300"])).toThrow();
  });

  it("gates each statistic on its minimum sample count", () => {
    const series = Array.from({ length: 300 }, (_, i) => 300 - i);
    expect(summarize(series.slice(0, 29))).toEqual({ samples: 29 });
    expect(summarize(series.slice(0, 30))).toEqual({
      samples: 30,
      medianMs: 285.5,
    });
    expect(summarize(series.slice(0, 299))).toEqual({
      samples: 299,
      medianMs: 151,
    });
    expect(summarize(series)).toEqual({
      samples: 300,
      medianMs: 150.5,
      p95Ms: 285,
    });
  });
});
