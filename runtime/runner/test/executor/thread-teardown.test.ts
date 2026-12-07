import { expect } from "@std/expect";

import { defer } from "@commonfabric/async/defer";
import { describe, it } from "@commonfabric/test-support/test";
import { useRealClock } from "@commonfabric/test-support/fake-clock";

import {
  holdTeardownConnection,
  TeardownWatch,
} from "../../src/executor/thread-teardown.ts";

// The worker under test runs on the real clock, and nothing here reads the
// clock of this thread.
useRealClock();

describe("thread-teardown", () => {
  describe("TeardownWatch", () => {
    it("settles a thread's `tornDown` once the thread has ended, not when it is terminated", async () => {
      // The thread is held in a synchronous wait when it is terminated, which
      // `terminate()` does not interrupt in a Deno `Worker`, so the thread
      // ends only once the test opens the gate, after which it marks the
      // gate's second slot.

      const watch = TeardownWatch.open();
      const worker = new Worker(
        new URL("../fixtures/teardown-thread.ts", import.meta.url),
        { type: "module" },
      );
      const gate = new Int32Array(new SharedArrayBuffer(8));
      try {
        const expected = watch.expect();
        let tornDown = false;
        const settled = expected.tornDown.then(() => {
          tornDown = true;
          return Atomics.load(gate, 1);
        });
        const connected = defer<void>();
        worker.onmessage = (event: MessageEvent<string>) => {
          if (event.data === "listening") {
            worker.postMessage({
              address: expected.address,
              gate: gate.buffer,
            });
          } else if (event.data === "connected") {
            connected.resolve();
          }
        };
        await connected.promise;

        worker.terminate();
        await new Promise<void>((resolve) => queueMicrotask(resolve));

        expect(tornDown).toBe(false);

        Atomics.store(gate, 0, 1);
        Atomics.notify(gate, 0);

        expect(await settled).toBe(1);
      } finally {
        Atomics.store(gate, 0, 1);
        Atomics.notify(gate, 0);
        worker.terminate();
        watch.close();
      }
    });

    it("closes a connection whose token it did not issue", async () => {
      const watch = TeardownWatch.open();
      try {
        const { address } = watch.expect();
        const connection = await Deno.connect({
          hostname: "127.0.0.1",
          port: address.port,
        });
        try {
          await connection.write(
            new TextEncoder().encode(crypto.randomUUID()),
          );

          expect(await connection.read(new Uint8Array(1))).toBeNull();
        } finally {
          connection.close();
        }
      } finally {
        watch.close();
      }
    });
  });

  describe("holdTeardownConnection()", () => {
    it("throws when nothing listens at the address", async () => {
      const watch = TeardownWatch.open();
      const { address } = watch.expect();
      watch.close();

      await expect(holdTeardownConnection(address)).rejects.toThrow();
    });
  });
});
