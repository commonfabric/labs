/** Cold-profile network budgets. Sizes are decimal bytes. */

/** Use the proposed CLIENT-61 tail budget for startup pending a narrower limit. */
export const ceilings = {
  // Real Lit cf-* components replaced the placeholder stubs in components.ts.
  js: 220_000,
  decodedJs: 750_000,
  wasm: 250_000,
  // Provisional headroom while CORE-17 uses the temporary 512 KiB WASM ceiling.
  startMs: 250,
};

/** Asset sizes, actual network totals and time through worker takeover. */
export interface NetworkSample {
  js: number;
  decodedJs: number;
  worker: number;
  decodedWorker: number;
  wasm: number;
  decodedWasm: number;
  workerTransfer: number;
  navigation: number;
  decodedNavigation: number;
  subresources: number;
  transfer: number;
  workerMs: number;
  startMs: number;
  interactiveMs: number;
  fromFirstByteMs: number;
}

/**
 * Runs in Chrome after takeover. Inline assets share one compression stream,
 * so only the navigation has a wire size. Gzip each executable separately to
 * check the independent budgets without double-counting them in the total.
 */
export async function networkSample(): Promise<NetworkSample> {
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
  return {
    js: await gzip(js) + workerSize,
    decodedJs: js.length + worker.length,
    worker: workerSize,
    decodedWorker: worker.length,
    wasm: await gzip(wasm),
    decodedWasm: wasm.length,
    workerTransfer: ready.detail,
    navigation: nav.encodedBodySize,
    decodedNavigation: nav.decodedBodySize,
    subresources: resources.reduce(
      (sum, entry) => sum + entry.encodedBodySize,
      0,
    ),
    transfer,
    workerMs: performance.getEntriesByName("row-worker")[0].duration,
    startMs: performance.getEntriesByName("row-start")[0].duration,
    interactiveMs: ready.startTime,
    fromFirstByteMs: ready.startTime - nav.responseStart,
  };
}

/** Enforces startup and both JS measures, with strict CORE-17 on request. */
export function checkBudget(
  sample: Pick<NetworkSample, keyof typeof ceilings | "decodedWasm">,
  strictWasm: boolean,
) {
  if (
    !Number.isFinite(sample.startMs) || sample.startMs <= 0 ||
    sample.startMs > ceilings.startMs
  ) {
    throw new Error(
      `WASM startup ${sample.startMs} ms exceeds or misses the ${ceilings.startMs} ms budget`,
    );
  }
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
