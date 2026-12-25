/**
 * The build's main module. Loaded by the shell's own page, it starts the
 * shell; an update imports it and calls `startRowShell`. A host that serves
 * the build from its own origin imports it for `DeviceIdentity` and
 * `mountAddress`, and nothing here touches its page.
 */

import type { SignedDescription } from "@commonfabric/client";
import {
  DeviceIdentity,
  type DeviceRequest,
  type EarlyStart,
  type Mount,
  mountAddress,
  type MountEnd,
  type MountOptions,
  type PatternAssets,
  startEarly,
} from "@commonfabric/lib-shell/row";

import { consumeDeviceLinkFragment } from "../lib/device-link.ts";
import { startRowShell } from "./entry.ts";

export {
  DeviceIdentity,
  type DeviceRequest,
  type Mount,
  mountAddress,
  type MountEnd,
  type MountOptions,
  type PatternAssets,
  startRowShell,
};

const script = document.querySelector<
  HTMLScriptElement & {
    cfDescription?: Promise<SignedDescription | undefined>;
  }
>(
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
  const initialDescription = Object.hasOwn(script, "cfDescription")
    ? script.cfDescription
    : undefined;
  delete script.cfDescription;
  // The worker, the connection and the key storage do not wait for the
  // deployment's description, nor for one another.
  let early: EarlyStart | undefined;
  if (
    worker && wasm && !history.state?.cfUpdate &&
    !location.pathname.startsWith("/join")
  ) {
    // Without a cached copy, the core loads beside the worker's script. The
    // worker loads it again where this fails.
    if (
      /^\/assets\/[a-f0-9]{64}\/commonfabric_core_wasm\.wasm$/.test(wasm)
    ) {
      fetch(new URL(wasm, location.origin), { redirect: "error" })
        .then((response) => response.arrayBuffer()).catch(() => {});
    }
    // A login does not use a prepared connection, and a link's holder has
    // still to confirm it.
    early = startEarly(
      new URL(location.origin),
      { worker, wasm },
      link.kind === "absent",
    );
  }
  await startRowShell(
    initial,
    early?.assets ?? (worker && wasm ? { worker, wasm } : undefined),
    link,
    initialDescription,
    early?.sockets,
  );
}
