/** Selects the signed deployment's newest assets on an update navigation. */

import { newestBuild } from "./reload.ts";

const boot = typeof document === "undefined"
  ? null
  : document.getElementById("boot");
if (boot && history.state?.cfUpdate) {
  const config = JSON.parse(boot.textContent!);
  const build = await newestBuild(
    new URL(location.href),
    config.identity,
  );
  // Use the same inline inputs as an uncached prefilled navigation. The new
  // module, worker and core must all use the bytes verified in this fetch.
  delete config.workerUrl;
  delete config.wasmUrl;
  config.worker = (await build.file("worker.js").bytes()).toBase64();
  config.wasm = (await build.file("commonfabric_core_wasm.wasm").bytes())
    .toBase64();
  boot.textContent = JSON.stringify(config);
  const { cfUpdate: _, ...state } = history.state;
  history.replaceState(state, "");
  const entry = URL.createObjectURL(await build.file("main.js").blob());
  try {
    await import(entry);
  } finally {
    URL.revokeObjectURL(entry);
  }
} else {
  // deno-lint-ignore cf-imports/no-inline-module-import -- Only the selected build may adopt the page and its socket.
  await import("../../demo/main.ts");
}
