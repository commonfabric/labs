/** Dedicated worker entry that owns one browser core instance. */

import { readCoreReply } from "../protocol/binary.ts";
import type { CoreBridge } from "./core-bridge.ts";
import type { WorkerCall, WorkerReply, WorkerRequest } from "./messages.ts";
import { bindWasmCore } from "./wasm.ts";

const scope = self as unknown as {
  onmessage: ((event: MessageEvent<WorkerRequest>) => void) | null;
  postMessage(message: WorkerReply, transfer?: Transferable[]): void;
};
let loading: Promise<CoreBridge> | undefined;
let failed = false;
let entered = false;

scope.onmessage = ({ data }) => {
  if (failed) return;
  if ("source" in data) {
    if (loading) {
      fail();
      return;
    }
    loading = load(data.source);
    loading.then(() => scope.postMessage({ ready: true, canPrepare: true }))
      .catch(fail);
    return;
  }
  if (!loading) {
    fail();
    return;
  }
  // All call reactions are registered in arrival order on the same load.
  loading.then((core) => run(core, data)).catch(fail);
};

async function load(
  source: string | WebAssembly.Module | Uint8Array<ArrayBuffer>,
): Promise<CoreBridge> {
  if (source instanceof Uint8Array) {
    const { instance } = await WebAssembly.instantiate(source);
    return bindWasmCore(instance.exports);
  }
  if (typeof source !== "string") {
    return bindWasmCore((await WebAssembly.instantiate(source)).exports);
  }
  const response = await fetch(source);
  if (!response.ok) throw new Error("Could not fetch the browser core");
  const { instance } =
    response.headers.get("content-type") === "application/wasm"
      ? await WebAssembly.instantiateStreaming(response)
      : await WebAssembly.instantiate(await response.arrayBuffer());
  return bindWasmCore(instance.exports);
}

/** Keeps the two ABI buffers separate even when they share one reply. */
async function run(core: CoreBridge, call: WorkerCall): Promise<void> {
  if (failed) return;
  const bytes = await execute(core, call);
  if (call.entry === "deliver" && call.nowMs !== undefined) {
    try {
      readCoreReply(bytes);
    } catch {
      // The host reads the same reply and learns why the core refused it.
      scope.postMessage({ id: call.id, bytes }, [bytes.buffer]);
      return;
    }
    const tick = await core.tick(call.nowMs, call.behind);
    scope.postMessage({ id: call.id, bytes, tick }, [
      bytes.buffer,
      tick.buffer,
    ]);
  } else {
    scope.postMessage({ id: call.id, bytes }, [bytes.buffer]);
  }
}

function execute(core: CoreBridge, call: WorkerCall) {
  if (!entered) {
    performance.mark("row-first-entry");
    entered = true;
  }
  switch (call.entry) {
    case "deliver":
      return core.deliver(call.bytes);
    case "submit":
      return core.submit(call.bytes, call.nowMs, call.mode);
    case "tick":
      return core.tick(call.nowMs, call.behind);
    case "unsubscribe":
      return core.unsubscribe(call.target);
  }
}

function fail(error?: unknown): void {
  if (failed) return;
  failed = true;
  // The core stops with one of these. Any other error may contain input data.
  scope.postMessage(
    error instanceof WebAssembly.RuntimeError || error instanceof RangeError
      ? { failed: true, trap: error }
      : { failed: true },
  );
}
