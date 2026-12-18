import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { ceilings, checkBudget } from "./budget.ts";

describe("budget", () => {
  const sample = {
    ...ceilings,
    decodedWasm: 1_000_000,
    decodedTotal: ceilings.decodedJs + 1_000_000,
  };

  it("enforces the combined gzip ceiling even when WASM alone can warn", () => {
    checkBudget(sample, false);
    const over = {
      ...sample,
      wasm: ceilings.total - sample.js + 1,
      total: ceilings.total + 1,
    };
    expect(() => checkBudget(over, false)).toThrow(
      "Combined WASM and client JS",
    );
    expect(() => checkBudget({ ...over, total: ceilings.total }, false))
      .toThrow("Combined WASM and client JS");
  });

  it("rejects inconsistent compressed and decoded totals", () => {
    for (const field of ["total", "decodedTotal"] as const) {
      expect(() => checkBudget({ ...sample, [field]: sample[field] - 1 }, true))
        .toThrow("Inconsistent client bundle sizes");
    }
  });
});
