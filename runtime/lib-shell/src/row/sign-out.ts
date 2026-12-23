/** Browser sign-out for hosts that share a device across tabs. */

import { DeviceIdentity } from "./device-identity.ts";

/**
 * Install once per page. Call the returned function from a trusted user action.
 * Only the initiating tab unlinks the device. Other tabs may receive the
 * notification after a new sign-in has already saved a different device.
 *
 * Each host drops its per-tab state before the reload. The normal pagehide
 * handlers close the mount and its transports. A page restored from the
 * back-forward cache must also check the current device before resuming.
 */
export function installBrowserSignOut(beforeReload: () => void) {
  const channel = new BroadcastChannel("cf.row.sign-out");
  globalThis.addEventListener("pagehide", () => channel.close(), {
    once: true,
  });
  globalThis.addEventListener("pageshow", (event) => {
    if (event.persisted) location.reload();
  });

  function leave() {
    channel.close();
    try {
      beforeReload();
    } finally {
      document.body.replaceChildren();
      location.reload();
    }
  }

  channel.onmessage = (event) => {
    if (event.data === "sign-out") leave();
  };
  return async () => {
    await DeviceIdentity.unlink(localStorage);
    channel.postMessage("sign-out");
    leave();
  };
}
