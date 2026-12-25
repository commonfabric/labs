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
  installBrowserSignOut,
  type Mount,
  mountAddress,
  type MountEnd,
  type MountOptions,
  type PatternAssets,
} from "@commonfabric/lib-shell/row";

import { consumeDeviceLinkFragment } from "../lib/device-link.ts";
import { invitationForMount, signInForMount, startRowShell } from "./entry.ts";

export { invitationClaims } from "./join-link.ts";

export {
  DeviceIdentity,
  type DeviceRequest,
  installBrowserSignOut,
  invitationForMount,
  type Mount,
  mountAddress,
  type MountEnd,
  type MountOptions,
  type PatternAssets,
  signInForMount,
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
  // Warm the immutable worker and core while the directory connects.
  // Their consumers retry through the normal loading path on a cache miss.
  if (
    worker && wasm && !history.state?.cfUpdate &&
    !location.pathname.startsWith("/join")
  ) {
    for (const asset of [worker, wasm]) {
      if (
        /^\/assets\/[a-f0-9]{64}\/(worker\.js|commonfabric_core_wasm\.wasm)$/
          .test(asset)
      ) {
        fetch(new URL(asset, location.origin), { redirect: "error" }).then((
          response,
        ) => response.arrayBuffer()).catch(() => {});
      }
    }
  }
  await startRowShell(
    initial,
    worker && wasm ? { worker, wasm } : undefined,
    link,
    initialDescription,
  );
}
