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

    describe("with a libsqlite3 it cannot bind", () => {
      // A connection of this thread stands in for one a worker left open;
      // nothing is closed, so the test closes it.

      let database: Database;

      beforeEach(() => {
        database = new Database(":memory:");
        ledger.record(database);
      });

      afterEach(() => {
        database.close();
      });

      it("reports why for a source whose path it cannot derive, and keeps the record", async () => {
        const left = await closeLeftConnections(ledger, { kind: "local" });

        expect(left).toEqual({
          closed: 0,
          problem: expect.stringContaining("DENO_SQLITE_LOCAL=1"),
        });
        expect(ledger.handles).toHaveLength(1);
      });

      it("reports why for a file that cannot be opened, on every call, and keeps the record", async () => {
        const path = `${directory}/missing-libsqlite3`;

        const left = await closeLeftConnections(ledger, { kind: "path", path });

        expect(left).toEqual({
          closed: 0,
          problem: expect.stringContaining(
            `$DENO_SQLITE_PATH names ${path}, whose connection symbols could ` +
              "not be bound",
          ),
        });
        expect(await closeLeftConnections(ledger, { kind: "path", path }))
          .toEqual(left);
        expect(ledger.handles).toHaveLength(1);
      });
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

    it("clears nothing from a second call of the function `record()` returned", () => {
      const single = ConnectionLedger.create(1);
      const first = new Database(":memory:");
      const second = new Database(":memory:");
      try {
        const unrecordFirst = single.record(first)!;
        unrecordFirst();
        single.record(second);

        unrecordFirst();

        expect(single.handles).toEqual([
          BigInt(Deno.UnsafePointer.value(second.unsafeHandle)),
        ]);
      } finally {
        first.close();
        second.close();
      }
    });

    it("refuses to record a closed connection", () => {
      const database = new Database(":memory:");
      database.close();

      expect(() => ledger.record(database)).toThrow(
        "a closed SQLite connection cannot be recorded",
      );
    });

    it("refuses a buffer that does not hold whole slots", () => {
      expect(() => new ConnectionLedger(new SharedArrayBuffer(12))).toThrow(
        RangeError,
      );
    });

    it("refuses a slot count that is not a positive whole number", () => {
      expect(() => ConnectionLedger.create(0)).toThrow(RangeError);
      expect(() => ConnectionLedger.create(1.5)).toThrow(RangeError);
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

    it("opens without recording its connection when the ledger is full", async () => {
      const full = ConnectionLedger.create(1);
      const holder = new Database(":memory:");
      try {
        full.record(holder);

        const engine = await Engine.open({
          url: store,
          connectionLedger: full,
        });
        Engine.close(engine);

        expect(full.handles).toEqual([
          BigInt(Deno.UnsafePointer.value(holder.unsafeHandle)),
        ]);
      } finally {
        holder.close();
      }
    });

    it("clears its record when opening the store fails", async () => {
      await Deno.writeTextFile(store, "not a SQLite database ".repeat(64));

      await expect(Engine.open({ url: store, connectionLedger: ledger }))
        .rejects.toThrow();

      expect(ledger.handles).toEqual([]);
    });
  });
});
