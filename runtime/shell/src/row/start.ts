/**
 * The build's main module. Loaded by the shell's own page, it starts the
 * shell; an update imports it and calls `startRowShell`. A host that serves
 * the build from its own origin imports it for `DeviceRequest`,
 * `DeviceIdentity` and `mountAddress`, and nothing here touches its page.
 */

import {
  DeviceIdentity,
  DeviceRequest,
  type Mount,
  mountAddress,
  type MountEnd,
  type MountOptions,
  type PatternAssets,
} from "@commonfabric/lib-shell/row";

import { consumeDeviceLinkFragment } from "../lib/device-link.ts";
import { startRowShell } from "./entry.ts";

export {
  DeviceIdentity,
  DeviceRequest,
  type Mount,
  mountAddress,
  type MountEnd,
  type MountOptions,
  type PatternAssets,
  startRowShell,
};

const script = document.querySelector<HTMLScriptElement>(
  "script[data-worker][data-wasm]",
);
if (script?.src === import.meta.url) {
  // A device link leaves the address bar before anything awaits.
  const link = consumeDeviceLinkFragment();
  const initial = location.href;
  if (/^\/join(?:\/|$)/.test(location.pathname)) {
    history.replaceState(null, "", "/join");
  }
  const { worker, wasm } = script.dataset;
  await startRowShell(
    initial,
    worker && wasm ? { worker, wasm } : undefined,
    link,
  );
}
