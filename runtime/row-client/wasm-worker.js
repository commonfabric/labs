const encoder = new TextEncoder();
const decoder = new TextDecoder();
let engine;

async function fetchAsset(url) {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`Could not load ${url}`);
  return response;
}

function invoke(core, operation, input) {
  const bytes = encoder.encode(input);
  const inputAddress = core.alloc(bytes.length) >>> 0;
  if (!inputAddress) throw new Error("Could not allocate engine input");
  new Uint8Array(core.memory.buffer, inputAddress, bytes.length).set(bytes);
  const result = operation(inputAddress, bytes.length);
  if (!result) {
    core.dealloc(inputAddress, bytes.length);
    throw new Error("Engine did not return a response");
  }
  const outputAddress = Number(BigInt.asUintN(32, result >> 32n));
  const outputLength = Number(BigInt.asUintN(32, result));
  try {
    return JSON.parse(
      decoder.decode(
        new Uint8Array(core.memory.buffer, outputAddress, outputLength),
      ),
    );
  } finally {
    core.dealloc(outputAddress, outputLength);
  }
}

async function loadCore() {
  const response = await fetchAsset("./core.wasm");
  if (response.headers.get("Content-Type") === "application/wasm") {
    return (await WebAssembly.instantiateStreaming(response)).instance.exports;
  }
  return (await WebAssembly.instantiate(await response.arrayBuffer())).instance
    .exports;
}

async function loadEngine() {
  const [core, plan] = await Promise.all([
    loadCore(),
    fetchAsset("./plans/lunch_poll.json").then((response) => response.text()),
  ]);
  const installed = invoke(core, core.install, plan);
  if (!installed.ok || installed.allRowsVisible !== true) {
    throw new Error("Lunch Poll plan does not support public prediction");
  }
  return core;
}

self.onmessage = async ({ data }) => {
  const { id, actor, snapshot, action, args, time } = data;
  try {
    const core = await (engine ??= loadEngine());
    const result = invoke(
      core,
      core.evaluate_prepared,
      JSON.stringify({
        op: "event",
        snapshot,
        actor,
        event: action,
        id,
        args,
        time,
      }),
    );
    if (result.ok) self.postMessage({ id, view: result.view });
  } catch {
    // Discard a trapped instance or failed load so the next event can retry.
    engine = undefined;
    self.postMessage({ id });
  }
};
