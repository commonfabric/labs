import { Database } from "@db/sqlite";
import { toFileUrl } from "@std/path";
import { expect } from "@std/expect";

import { defer } from "@commonfabric/async/defer";
import { terminateWorker } from "@commonfabric/platform/worker-lifetime";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import * as Engine from "../v2/engine.ts";
import {
  closeLeftConnections,
  ConnectionLedger,
} from "../v2/sqlite/connection-ledger.ts";
import type {
  LedgerWorkerReport,
  LedgerWorkerRequest,
} from "./support/connection-ledger-worker.ts";

describe("connection-ledger", () => {
  let directory: string;
  let store: URL;
  let ledger: ConnectionLedger;

  /**
   * Has a worker open an engine over the store, recording its connection in
   * `ledger`, closing the engine first when `close` says so, and resolves
   * once the worker's thread has ended.
   */
  const runWorker = async (close: boolean): Promise<void> => {
    const worker = new Worker(
      new URL("./support/connection-ledger-worker.ts", import.meta.url),
      { type: "module" },
    );
    const reported = defer<LedgerWorkerReport>();
    worker.onmessage = (event: MessageEvent<"ready" | LedgerWorkerReport>) => {
      if (event.data !== "ready") {
        reported.resolve(event.data);
        return;
      }
      worker.postMessage(
        {
          ledger: ledger.buffer,
          store: store.href,
          close,
        } satisfies LedgerWorkerRequest,
      );
    };
    worker.onerror = (event) => {
      event.preventDefault();
      reported.reject(new Error(event.message));
    };
    const { lifetimeLock } = await reported.promise;
    expect(lifetimeLock).toBeDefined();
    await terminateWorker(worker, lifetimeLock);
  };

  /**
   * Writes to the store from a connection of this thread, and returns whether
   * a truncating checkpoint then found a reader in its way.
   */
  const checkpointBusy = (): boolean => {
    const database = new Database(store);
    try {
      database.exec(
        "CREATE TABLE IF NOT EXISTS probe (n INTEGER); " +
          "INSERT INTO probe VALUES (1);",
      );
      const { busy } = database.prepare("PRAGMA wal_checkpoint(TRUNCATE)")
        .get() as { busy: number };
      return busy !== 0;
    } finally {
      database.close();
    }
  };

  beforeEach(async () => {
    directory = await Deno.makeTempDir({ prefix: "connection-ledger-" });
    store = toFileUrl(`${directory}/store.sqlite`);
    ledger = ConnectionLedger.create();
  });

  afterEach(async () => {
    await Deno.remove(directory, { recursive: true });
  });

  describe("closeLeftConnections()", () => {
    it("closes the connection of a worker that ended without closing it, so a checkpoint completes", async () => {
      // The worker ends part way through a read, whose transaction holds the
      // checkpoint back until the connection is closed.

      await runWorker(false);
      expect(ledger.handles).toHaveLength(1);
      expect(checkpointBusy()).toBe(true);

      expect(await closeLeftConnections(ledger)).toEqual({ closed: 1 });

      expect(ledger.handles).toEqual([]);
      expect(checkpointBusy()).toBe(false);
    });

    it("closes nothing for a worker that closed its engine itself", async () => {
      await runWorker(true);

      expect(ledger.handles).toEqual([]);
      expect(await closeLeftConnections(ledger)).toEqual({ closed: 0 });
      expect(checkpointBusy()).toBe(false);
    });
  });

  describe("ConnectionLedger", () => {
    it("returns `undefined` from `record()` once every slot is taken", () => {
      const full = ConnectionLedger.create(1);
      const first = new Database(":memory:");
      const second = new Database(":memory:");
      try {
        const unrecord = full.record(first);

        expect(unrecord).toBeDefined();
        expect(full.record(second)).toBeUndefined();
        expect(full.handles).toHaveLength(1);

        unrecord!();

        expect(full.handles).toEqual([]);
      } finally {
        first.close();
        second.close();
      }
    });

    it("refuses a buffer that does not hold whole slots", () => {
      expect(() => new ConnectionLedger(new SharedArrayBuffer(12))).toThrow(
        RangeError,
      );
    });
  });

  describe("Engine", () => {
    it("records its connection while open and clears it on close", async () => {
      const engine = await Engine.open({
        url: store,
        connectionLedger: ledger,
      });

      expect(ledger.handles).toEqual([
        BigInt(Deno.UnsafePointer.value(engine.database.unsafeHandle)),
      ]);

      Engine.close(engine);

      expect(ledger.handles).toEqual([]);
    });
  });
});
