import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { ceilings, checkBudget } from "./budget.ts";

describe("budget", () => {
  const sample = {
    ...ceilings,
    decodedWasm: 1_000_000,
    decodedTotal: ceilings.decodedJs + 1_000_000,
  };

  it("enforces the combined gzip ceiling under strict checking and warns otherwise", () => {
    checkBudget(sample, true);
    const over = {
      ...sample,
      wasm: ceilings.total - sample.js + 1,
      total: ceilings.total + 1,
    };
    checkBudget(over, false);
    expect(() => checkBudget(over, true)).toThrow(
      "Combined WASM and client JS",
    );
    expect(() => checkBudget({ ...over, total: ceilings.total }, false))
      .toThrow("Inconsistent client bundle sizes");
  });

  it("enforces the 150 ms startup limit even when size checks warn", () => {
    checkBudget({ ...sample, startMs: 150 }, false);
    expect(() => checkBudget({ ...sample, startMs: 150.1 }, false))
      .toThrow("WASM startup");
  });

  it("allows five times the local startup budget on shared CI runners", () => {
    checkBudget({ ...sample, startMs: 750 }, false, "ci");
    for (const startMs of [0, NaN, Infinity, 750.1]) {
      expect(() => checkBudget({ ...sample, startMs }, false, "ci"))
        .toThrow("750 ms budget");
    }
    expect(() => checkBudget({ ...sample, js: sample.js + 1 }, false, "ci"))
      .toThrow("client script");
  });

  it("rejects inconsistent compressed and decoded totals", () => {
    for (const field of ["total", "decodedTotal"] as const) {
      expect(() => checkBudget({ ...sample, [field]: sample[field] - 1 }, true))
        .toThrow("Inconsistent client bundle sizes");
    }
  });
});
