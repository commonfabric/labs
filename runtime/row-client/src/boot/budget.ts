/** Cold-profile network budgets. Sizes are decimal bytes. */

/** Provisional JS budgets pending M0 numbers. CORE-17 fixes the WASM limit. */
export const ceilings = { js: 150_000, decodedJs: 500_000, wasm: 250_000 };

/** Bytes and elapsed time through the first successful core delivery. */
export interface NetworkSample {
  js: number;
  decodedJs: number;
  wasm: number;
  decodedWasm: number;
  transfer: number;
  startMs: number;
}

/** Counts every script and WebAssembly response on the cold page. */
export function networkSample(): NetworkSample {
  const sample = {
    js: 0,
    decodedJs: 0,
    wasm: 0,
    decodedWasm: 0,
    transfer: 0,
    startMs: performance.getEntriesByName("row-start")[0].duration,
  };
  for (
    const entry of performance.getEntriesByType(
      "resource",
    ) as PerformanceResourceTiming[]
  ) {
    const path = new URL(entry.name).pathname;
    if (path.endsWith(".wasm")) {
      sample.wasm += entry.encodedBodySize;
      sample.decodedWasm += entry.decodedBodySize;
    } else if (entry.initiatorType === "script" || /\.m?js$/.test(path)) {
      sample.js += entry.encodedBodySize;
      sample.decodedJs += entry.decodedBodySize;
    } else continue;
    if (
      !entry.transferSize || !entry.encodedBodySize || !entry.decodedBodySize
    ) throw new Error("Missing cold network record");
    sample.transfer += entry.transferSize;
  }
  return sample;
}

/** Checks both JS measures and optionally enforces the fixed CORE-17 gate. */
export function checkBudget(sample: NetworkSample, strictWasm: boolean) {
  if (
    [sample.js, sample.wasm, sample.decodedJs, sample.decodedWasm].some((n) =>
      !Number.isSafeInteger(n) || n <= 0
    ) || sample.js > ceilings.js ||
    sample.decodedJs > ceilings.decodedJs
  ) throw new Error("Invalid or over-budget client script");
  if (sample.wasm > ceilings.wasm) {
    if (strictWasm) throw new Error("CORE-17 exceeds 250000 compressed bytes");
    console.warn("CORE-17 exceeds 250000 compressed bytes");
  }
}
