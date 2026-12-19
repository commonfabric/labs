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

  it("rejects inconsistent compressed and decoded totals", () => {
    for (const field of ["total", "decodedTotal"] as const) {
      expect(() => checkBudget({ ...sample, [field]: sample[field] - 1 }, true))
        .toThrow("Inconsistent client bundle sizes");
    }
  });
});
