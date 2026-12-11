const encoder = new TextEncoder();
const decoder = new TextDecoder();
let engine;
const installed = new WeakMap();
const operationAssets = new Map([
  ["search", "./search.wasm"],
  ["text", "./text.wasm"],
  ["callback", "./text.wasm"],
]);
const operationModules = new Map();

async function runOperation(request) {
  const { family } = request;
  const asset = operationAssets.get(family);
  if (!asset) throw new Error("Unknown operation family");
  let pending = operationModules.get(asset);
  if (!pending) {
    pending = loadCore(asset);
    operationModules.set(asset, pending);
  }
  try {
    const core = await pending;
    return invoke(core, core.run_operation, JSON.stringify(request));
  } catch (error) {
    if (operationModules.get(asset) === pending) {
      operationModules.delete(asset);
    }
    throw error;
  }
}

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

async function loadCore(url) {
  const response = await fetchAsset(url);
  if (response.headers.get("Content-Type") === "application/wasm") {
    return (await WebAssembly.instantiateStreaming(response)).instance.exports;
  }
  return (await WebAssembly.instantiate(await response.arrayBuffer())).instance
    .exports;
}

async function prediction(core, request) {
  const { name, digest } = request;
  if (
    typeof name !== "string" || !/^[a-z][a-z0-9_-]*$/.test(name) ||
    (digest === undefined
      ? name !== "lunch_poll"
      : typeof digest !== "string" || !/^[0-9a-f]{64}$/.test(digest))
  ) {
    throw new Error("Invalid local prediction identity");
  }
  const identity = JSON.stringify([name, digest]);
  if (identity !== installed.get(core)) {
    const version = digest ? `?digest=${digest}` : "";
    const plan = await fetchAsset(`./plans/${name}.json${version}`)
      .then((response) => response.text());
    const checked = invoke(core, core.install, plan);
    installed.delete(core);
    if (!checked.ok || checked.allRowsVisible !== true) {
      throw new Error("Plan does not support public prediction");
    }
    installed.set(core, identity);
  }
  const { id, actor, snapshot, action, args, time } = request;
  return invoke(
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
}

async function checkSearchTerms(id, query) {
  if (typeof query !== "string" || query.length > 512) return;
  try {
    const input = {
      version: 1,
      family: "search",
      operation: "tokenize",
      inputs: [{
        kind: "utf16",
        value: Array.from(
          { length: query.length },
          (_, index) => query.charCodeAt(index),
        ),
      }],
      fuel: 262144,
    };
    const result = await runOperation(input);
    if (result.ok && result.output?.kind === "array") {
      self.postMessage({
        kind: "search-preview",
        id,
        empty: result.output.value.length === 0,
      });
    }
  } catch {
    // The authoritative search remains available when local preview fails.
  }
}

self.onmessage = async ({ data }) => {
  if (data.kind === "search-preview") {
    await checkSearchTerms(data.id, data.query);
    return;
  }
  if (data.kind === "operation") {
    const { id, request } = data;
    try {
      const reply = await runOperation(request);
      self.postMessage({ kind: "operation", id, reply });
    } catch {
      self.postMessage({ kind: "operation", id });
    }
    return;
  }
  const { id, name, room, digest, actor } = data;
  try {
    const core = await (engine ??= loadCore("./core.wasm"));
    const result = await prediction(core, data);
    if (result.ok) {
      self.postMessage({
        id,
        name,
        room,
        digest,
        actorId: actor.id,
        view: result.view,
      });
    }
  } catch {
    // Discard a trapped instance or failed load so the next event can retry.
    engine = undefined;
  }
};
