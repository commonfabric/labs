/** Cold-profile network budgets. Sizes are decimal bytes. */

/** First-screen byte limits and time to first WASM entry in milliseconds. */
export const ceilings = {
  js: 220_000,
  decodedJs: 750_000,
  wasm: 250_000,
  total: 470_000,
  startMs: 150,
};

/** Asset sizes, actual network totals and time through worker takeover. */
export interface NetworkSample {
  js: number;
  decodedJs: number;
  worker: number;
  decodedWorker: number;
  wasm: number;
  decodedWasm: number;

  /** Sum of the gzipped client, worker and WASM sizes. */
  total: number;

  /** Combined executable bytes after decoding, including the worker once. */
  decodedTotal: number;

  workerTransfer: number;
  navigation: number;
  decodedNavigation: number;
  subresources: number;
  transfer: number;
  workerMs: number;
  /** First response byte to the worker entering the core. */
  startMs: number;
  /** First response byte to the page receiving the first core reply. */
  deliveryMs: number;
  interactiveMs: number;
  fromFirstByteMs: number;
}

/**
 * Runs in Chrome after takeover. Inline assets share one compression stream,
 * so the sum of separately gzipped executables measures the bundle budget.
 * The navigation and transfer fields measure actual network traffic.
 */
export async function networkSample(
  workerEntry: number,
): Promise<NetworkSample> {
  const gzip = async (bytes: Uint8Array<ArrayBuffer>) => {
    const stream = new Blob([bytes]).stream().pipeThrough(
      new CompressionStream("gzip"),
    );
    return (await new Response(stream).arrayBuffer()).byteLength;
  };
  const wasm = Uint8Array.fromBase64(
    document.getElementById("core")!.textContent!,
  );
  const worker = new TextEncoder().encode(
    document.getElementById("worker")!.textContent!,
  );
  const js = new TextEncoder().encode(
    document.getElementById("client")!.textContent!,
  );
  const [nav] = performance.getEntriesByType(
    "navigation",
  ) as PerformanceNavigationTiming[];
  const ready = performance.getEntriesByName(
    "row-interactive",
  )[0] as PerformanceMark;
  const resources =
    (performance.getEntriesByType("resource") as PerformanceResourceTiming[])
      .filter((entry) =>
        entry.startTime <= ready.startTime && /^https?:/.test(entry.name)
      );
  let transfer = 0;
  for (const entry of [nav, ...resources]) {
    if (
      !entry.transferSize || !entry.encodedBodySize || !entry.decodedBodySize
    ) {
      throw new Error("Missing cold network record for " + entry.name);
    }
    transfer += entry.transferSize;
  }
  const workerSize = await gzip(worker);
  const jsSize = await gzip(js) + workerSize;
  const wasmSize = await gzip(wasm);
  const decodedJs = js.length + worker.length;
  return {
    js: jsSize,
    decodedJs,
    worker: workerSize,
    decodedWorker: worker.length,
    wasm: wasmSize,
    decodedWasm: wasm.length,
    total: jsSize + wasmSize,
    decodedTotal: decodedJs + wasm.length,
    workerTransfer: ready.detail,
    navigation: nav.encodedBodySize,
    decodedNavigation: nav.decodedBodySize,
    subresources: resources.reduce(
      (sum, entry) => sum + entry.encodedBodySize,
      0,
    ),
    transfer,
    workerMs: performance.getEntriesByName("row-worker")[0].duration,
    // The worker and page have different time origins.
    startMs: workerEntry - performance.timeOrigin - nav.responseStart,
    deliveryMs: performance.getEntriesByName("row-start")[0].duration,
    interactiveMs: ready.startTime,
    fromFirstByteMs: ready.startTime - nav.responseStart,
  };
}

/** Enforces startup, JS and consistency limits, with strict WASM/combined checks on request. */
export function checkBudget(
  sample: Pick<
    NetworkSample,
    keyof typeof ceilings | "decodedWasm" | "decodedTotal"
  >,
  strictWasm: boolean,
  environment: "local" | "ci" = "local",
) {
  // Shared runners catch large regressions. Measure the target locally.
  const limit = environment === "ci" ? 5 * ceilings.startMs : ceilings.startMs;
  if (
    !Number.isFinite(sample.startMs) || sample.startMs <= 0 ||
    sample.startMs > limit
  ) {
    throw new Error(
      `WASM startup ${sample.startMs} ms exceeds or misses the ${limit} ms budget`,
    );
  }
  if (
    [sample.js, sample.wasm, sample.decodedJs, sample.decodedWasm].some((n) =>
      !Number.isSafeInteger(n) || n <= 0
    ) || sample.js > ceilings.js ||
    sample.decodedJs > ceilings.decodedJs
  ) throw new Error("Invalid or over-budget client script");
  const total = sample.js + sample.wasm;
  if (
    sample.total !== total ||
    sample.decodedTotal !== sample.decodedJs + sample.decodedWasm ||
    !Number.isSafeInteger(sample.decodedTotal)
  ) throw new Error("Inconsistent client bundle sizes");
  if (total > ceilings.total) {
    const message =
      `Combined WASM and client JS exceed ${ceilings.total} gzip bytes (${total})`;
    if (strictWasm) throw new Error(message);
    console.warn(message);
  }
  if (sample.wasm > ceilings.wasm) {
    if (strictWasm) throw new Error("CORE-17 exceeds 250000 compressed bytes");
    console.warn("CORE-17 exceeds 250000 compressed bytes");
  }
}
