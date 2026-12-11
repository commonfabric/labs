/** Runs the authored source flow report through the portable Wasm kernel. */

import { analyzePatternFlows } from "@commonfabric/pattern-compiler";

export async function loadFlowCheck(wasmPath: string) {
  const { instance } = await WebAssembly.instantiate(
    await Deno.readFile(wasmPath),
  );
  const { alloc, check_flows, dealloc, memory } = instance.exports as {
    alloc(length: number): number;
    check_flows(address: number, length: number): bigint;
    dealloc(address: number, length: number): void;
    memory: WebAssembly.Memory;
  };

  if (typeof check_flows !== "function") {
    throw new Error("The portable module does not export check_flows");
  }
  return (frame: Uint8Array): Uint8Array => {
    const address = alloc(frame.length);
    if (address === 0) throw new Error("Flow request allocation refused");
    new Uint8Array(memory.buffer, address, frame.length).set(frame);
    const packed = check_flows(address, frame.length);
    if (packed === 0n) {
      dealloc(address, frame.length);
      throw new Error("Flow request buffer refused");
    }
    const replyAddress = Number(BigInt.asUintN(32, packed >> 32n));
    const length = Number(packed & 0xffff_ffffn);
    try {
      return new Uint8Array(memory.buffer, replyAddress, length).slice();
    } finally {
      dealloc(replyAddress, length);
    }
  };
}

if (import.meta.main) {
  const [wasmPath, ...sources] = Deno.args;
  if (!wasmPath || !sources.length) {
    throw new Error(
      "Pass the portable Wasm module and at least one pattern source",
    );
  }
  const check = await loadFlowCheck(wasmPath);
  const reports = sources.map((source) => ({
    source,
    ...analyzePatternFlows(source, check),
  }));
  console.log(JSON.stringify(reports, null, 2));
  if (
    reports.some((report) =>
      !report.ok ||
      report.diagnostics.some((item) =>
        "severity" in item && item.severity === "error"
      )
    )
  ) {
    Deno.exitCode = 1;
  }
}
