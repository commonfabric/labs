/**
 * A worker that opens an engine over a store, recording its connection in the
 * ledger the test hands it, and starts reading a table without finishing, so
 * that the connection holds a read transaction open as a thread ended part
 * way through a read does. Closes the engine first when the request says so.
 * Posts `"ready"` once it listens, since a message that reaches a worker before
 * it has a listener is dropped, and a {@link LedgerWorkerReport} once it has
 * done what the request asks.
 */

import { holdWorkerLifetimeLock } from "@commonfabric/platform/worker-lifetime";

import * as Engine from "../../v2/engine.ts";
import { ConnectionLedger } from "../../v2/sqlite/connection-ledger.ts";

/** What the test asks of the worker. */
export type LedgerWorkerRequest = {
  /** The buffer of the ledger the engine records its connection in. */
  ledger: SharedArrayBuffer;

  /** The store's file URL. */
  store: string;

  /** Whether the worker closes the engine before it reports. */
  close: boolean;
};

/** What the worker posts once it has opened, and maybe closed, the engine. */
export type LedgerWorkerReport = {
  /** The worker's lifetime lock, which `terminateWorker()` waits on. */
  lifetimeLock: string | undefined;
};

self.addEventListener("message", async (event) => {
  const { ledger, store, close } =
    (event as MessageEvent<LedgerWorkerRequest>).data;
  const engine = await Engine.open({
    url: new URL(store),
    connectionLedger: new ConnectionLedger(ledger),
  });
  engine.database.prepare("SELECT * FROM branch")[Symbol.iterator]().next();
  if (close) Engine.close(engine);
  self.postMessage(
    {
      lifetimeLock: await holdWorkerLifetimeLock(),
    } satisfies LedgerWorkerReport,
  );
});
self.postMessage("ready");
