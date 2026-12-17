/** Selects the signed deployment's newest assets on an update navigation. */

import { newestBuild } from "./reload.ts";

const boot = document.getElementById("boot");
if (boot && history.state?.cfUpdate) {
  const config = JSON.parse(boot.textContent!);
  const build = await newestBuild(
    new URL(location.href),
    config.identity,
    fetch,
    "startup",
  );
  config.workerUrl = URL.createObjectURL(await build.file("worker.js").blob());
  config.wasmUrl = URL.createObjectURL(
    await build.file("commonfabric_core_wasm.wasm").blob(),
  );
  boot.textContent = JSON.stringify(config);
  const { cfUpdate: _, ...state } = history.state;
  history.replaceState(state, "");
  const entry = URL.createObjectURL(await build.file("main.js").blob());
  try {
    await import(entry);
  } finally {
    URL.revokeObjectURL(entry);
  }
} else if (boot) {
  // deno-lint-ignore cf-imports/no-inline-module-import -- Only the selected build may adopt the page and its socket.
  await import("./browser.ts");
} else {
  // deno-lint-ignore cf-imports/no-inline-module-import -- A static page uses the dedicated worker asset.
  await import("../../demo/native.ts");
}
