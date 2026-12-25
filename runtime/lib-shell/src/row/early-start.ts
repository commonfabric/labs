/** Work of a page's start that needs nothing from the deployment's description. */

import { binaryRecords } from "@commonfabric/client/host";
import { openWorkerCore, type WorkerCore } from "@commonfabric/client/worker";

import { SessionSockets } from "../../../client/src/host/session-sockets.ts";
import type { PatternAssets } from "./mount.ts";

/** What a page started before the deployment's description was verified. */
export interface EarlyStart {
  /** Holds the prepared connection, for `browserDeployment()`. */
  sockets: SessionSockets;

  /** The page's assets, whose worker the first view takes over. */
  assets: PatternAssets;
}

/**
 * Starts the connection to the deployment, the key storage and the worker at
 * once. The page's own `origin` serves the deployment and the assets. The
 * connection goes to the address that servers state in their description, and
 * closes where the verified one states another. A page that does not open a
 * device's session passes false for `connect`.
 */
export function startEarly(
  origin: URL,
  assets: PatternAssets,
  connect = true,
): EarlyStart {
  // What the browser refuses with an exception fails again, and is reported,
  // where the session or the view starts its own.
  function attempt<T>(start: () => T) {
    try {
      return start();
    } catch {
      return undefined;
    }
  }
  const sockets = new SessionSockets();
  if (connect) {
    const socket = new URL("/ws", origin);
    socket.protocol = origin.protocol === "https:" ? "wss:" : "ws:";
    attempt(() => sockets.prepare(socket));
  }
  // The browser keeps the database ready for a moment after a first read.
  // This key holds nothing. A failure shows again where a record is read, also
  // where the browser blocks storage and `localStorage` itself throws.
  (async () => await binaryRecords(localStorage).read(""))().catch(() => {});
  const wasm = new URL(assets.wasm, origin);
  let worker: WorkerCore | undefined = attempt(() =>
    openWorkerCore(wasm, new URL(assets.worker, origin))
  );
  // Without a cached copy, the core loads beside the worker's script. The
  // worker loads it again where this fails. Only a path that names the content
  // is sure to be cached.
  if (
    /^\/assets\/[a-f0-9]{64}\/commonfabric_core_wasm\.wasm$/.test(assets.wasm)
  ) {
    fetch(wasm, { redirect: "error" })
      .then((response) => response.arrayBuffer()).catch(() => {});
  }
  return {
    sockets,
    assets: {
      ...assets,
      startedWorker() {
        const started = worker;
        worker = undefined;
        // A view can need the worker minutes after it failed to load.
        return started?.failed ? undefined : started;
      },
    },
  };
}
