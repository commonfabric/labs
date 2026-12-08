/**
 * A worker thread that, given a teardown address and a gate, connects to the
 * address, posts `connected`, and then holds its thread until the gate's first
 * slot is set, after which it sets the second slot (`thread-teardown.test.ts`).
 * Posts `listening` once it listens.
 */

import { servingWorkerPort } from "../../src/executor/serving-thread.ts";
import {
  holdTeardownConnection,
  type TeardownAddress,
} from "../../src/executor/thread-teardown.ts";

const port = servingWorkerPort();
port.addEventListener("message", async (event: MessageEvent) => {
  const { address, gate } = event.data as {
    address: TeardownAddress;
    gate: SharedArrayBuffer;
  };
  await holdTeardownConnection(address);
  port.postMessage("connected");
  const slots = new Int32Array(gate);
  Atomics.wait(slots, 0, 0);
  Atomics.store(slots, 1, 1);
});
port.postMessage("listening");
