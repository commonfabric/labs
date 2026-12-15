/** Starts the pinned entry only on navigation. Update imports call it explicitly. */

import { startRowShell } from "./entry.ts";

export { startRowShell };

const script = document.querySelector<HTMLScriptElement>(
  "script[data-worker][data-wasm]",
);
if (script?.src === import.meta.url) {
  const initial = location.href;
  if (/^\/row\/join(?:\/|$)/.test(location.pathname)) {
    history.replaceState(null, "", "/row/join");
  }
  const { worker, wasm } = script.dataset;
  await startRowShell(initial, worker && wasm ? { worker, wasm } : undefined);
}
