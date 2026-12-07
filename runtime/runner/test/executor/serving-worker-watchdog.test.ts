import { expect } from "@std/expect";
import { toFileUrl } from "@std/path";
import { defer } from "@commonfabric/async/defer";
import { Identity } from "@commonfabric/identity";
import * as Engine from "@commonfabric/memory/v2/engine";
import { describe, it } from "@commonfabric/test-support/test";
import { useRealClock } from "@commonfabric/test-support/fake-clock";

import {
  ServingWorkerPool,
  type ServingWorkerPoolOptions,
} from "../../src/executor/serving-worker-host.ts";
import { getServingLoopStats } from "../../src/executor/stats.ts";
import type { MemorySpace } from "../../src/storage/interface.ts";
import { newSharedServer } from "../memory-v2-test-utils.ts";

// This file runs on the real clock because it runs the serving loop in a real
// Worker, whose heartbeat timer ticks on the real clock. Auto-advance would run
// the watchdog's timer at once, and it would kill a healthy worker for the
// silence.
useRealClock();

const spaceSigner = await Identity.fromPassphrase("watchdog space");
const space = spaceSigner.did() as MemorySpace;
const serviceSigner = await Identity.fromPassphrase("watchdog service");

describe("serving-worker-watchdog", () => {
  /** Returns the receipt of `verb` run on a worker of its own. */
  const receiptOfVerb = async (verb: string): Promise<unknown> => {
    const directory = await Deno.makeTempDir({ prefix: "watchdog-" });
    const server = newSharedServer({
      subscriptionRefreshDelayMs: 0,
      store: toFileUrl(`${directory}/`),
    });
    const worker = new ServingWorkerPool({
      server,
      identity: serviceSigner,
      apiUrl: new URL(import.meta.url),
      workerModule: new URL(
        "../support/stalling-serving-worker.ts",
        import.meta.url,
      ),
      ensureSpaceRoots: false,
      policy: { flushDeadlineMs: 5_000, idleParkMs: 600_000 },
    });
    try {
      const { receipt } = await worker.runLifecycleVerb(space, {
        name: verb,
        request: {},
      });
      return receipt;
    } finally {
      await worker.close();
      await server.close();
      await Deno.remove(directory, { recursive: true });
    }
  };

  /**
   * Has the watchdog kill a worker whose thread a verb holds after the worker
   * has opened the space's store, then releases the thread, and checks that
   * the pool closes the worker's connection to the store. Where `heldPastKill`
   * says the kill leaves the thread held, as it does a Deno `Worker`'s, it
   * also checks that the pool closed nothing while the thread was held.
   */
  const expectLeftConnectionClosed = async (
    over: Pick<ServingWorkerPoolOptions, "heapLimitMb">,
    { heldPastKill }: { heldPastKill: boolean },
  ): Promise<void> => {
    const directory = await Deno.makeTempDir({ prefix: "watchdog-" });
    const server = newSharedServer({
      subscriptionRefreshDelayMs: 0,
      store: toFileUrl(`${directory}/`),
    });
    const killed = defer<void>();
    const reports: number[] = [];
    const closed = defer<number>();
    const worker = new ServingWorkerPool({
      server,
      identity: serviceSigner,
      apiUrl: new URL(import.meta.url),
      workerModule: new URL(
        "../support/stalling-serving-worker.ts",
        import.meta.url,
      ),
      ensureSpaceRoots: false,
      policy: {
        flushDeadlineMs: 5_000,
        idleParkMs: 600_000,
        failureParkBackoffBaseMs: 0,
      },
      watchdogIntervalMs: 1_000,
      onWorkerClosed: (_spaces, cause) => {
        if (cause === "failed") killed.resolve();
      },
      onWorkerConnectionsClosed: (count) => {
        reports.push(count);
        closed.resolve(count);
      },
      ...over,
    });
    const release = new SharedArrayBuffer(4);
    try {
      expect(
        (await worker.runLifecycleVerb(space, { name: "serve", request: {} }))
          .receipt,
      ).toBe("served");

      await expect(
        worker.runLifecycleVerb(space, { name: "hold", request: { release } }),
      ).rejects.toThrow();
      await killed.promise;
      await worker.accessForTestingOnly.waiting.get(space)?.resumed;

      if (heldPastKill) expect(reports).toEqual([]);

      Atomics.store(new Int32Array(release), 0, 1);
      Atomics.notify(new Int32Array(release), 0);

      expect(await closed.promise).toBe(1);
    } finally {
      Atomics.store(new Int32Array(release), 0, 1);
      Atomics.notify(new Int32Array(release), 0);
      await worker.close();
      await server.close();
      await Deno.remove(directory, { recursive: true });
    }
  };

  it("gives a timer on a worker's thread a turn during a compile", async () => {
    // The heartbeat the watchdog listens for is a timer on that thread, so a
    // compile that gave it no turn would read as a stalled thread once it
    // outlasted the watchdog's limit.
    expect(await receiptOfVerb("compile")).toBeGreaterThan(0);
  });

  it("gives a timer a turn during a serving runtime's evaluation of a graph, and during no other's in Deno", async () => {
    const [serving, other] = await receiptOfVerb("evaluate") as number[];
    expect(serving).toBeGreaterThan(0);
    expect(other).toBe(0);
  });

  it("kills a worker whose thread stalled holding a lease, serves its space from a fresh one, and refuses its commits", async () => {
    // A real worker's thread, stopped: the part a stand-in cannot show is that
    // a thread that has stopped can be terminated at all, and that its
    // successor then serves the space. The short interval keeps the kill inside
    // the time a test has, and leaves six seconds of silence to reach it, which
    // nothing a worker does on its way up approaches.
    const directory = await Deno.makeTempDir({ prefix: "watchdog-" });
    const server = newSharedServer({
      subscriptionRefreshDelayMs: 0,
      store: toFileUrl(`${directory}/`),
    });
    const killed = defer<void>();
    const worker = new ServingWorkerPool({
      server,
      identity: serviceSigner,
      apiUrl: new URL(import.meta.url),
      workerModule: new URL(
        "../support/stalling-serving-worker.ts",
        import.meta.url,
      ),
      ensureSpaceRoots: false,
      policy: {
        flushDeadlineMs: 5_000,
        idleParkMs: 600_000,
        failureParkBackoffBaseMs: 0,
      },
      watchdogIntervalMs: 1_000,
      onWorkerClosed: (_spaces, cause) => {
        if (cause === "failed") killed.resolve();
      },
    });
    try {
      const engine = await server.engineForSpace(space);
      expect(
        (await worker.runLifecycleVerb(space, { name: "serve", request: {} }))
          .receipt,
      ).toBe("served");
      const stalled = engine.executionLeases.holderOf(space);
      expect(stalled).toBeDefined();

      await expect(
        worker.runLifecycleVerb(space, { name: "stall", request: {} }),
      ).rejects.toThrow();
      await killed.promise;
      // The space waits out its worker's teardown, and is then left unplaced,
      // since nothing but the verbs asks for it.
      await worker.accessForTestingOnly.waiting.get(space)?.resumed;

      expect(getServingLoopStats()?.lease.lost).toBe(1);
      expect(
        (await worker.runLifecycleVerb(space, { name: "serve", request: {} }))
          .receipt,
      ).toBe("served");
      const successor = engine.executionLeases.holderOf(space);
      expect(successor).toBeDefined();
      expect(successor).not.toBe(stalled);

      const head = Engine.serverSeq(engine);
      expect(() =>
        Engine.applyCommit(engine, {
          sessionId: stalled!,
          space,
          commit: {
            localSeq: 1_000_000,
            reads: { confirmed: [], pending: [] },
            operations: [{
              op: "set",
              id: "of:from-the-stalled-worker",
              value: { value: {} },
            }],
          },
          commitClass: "derived",
          holder: stalled!,
        })
      ).toThrow("execution lease");
      expect(Engine.serverSeq(engine)).toBe(head);
    } finally {
      await worker.close();
      await server.close();
      await Deno.remove(directory, { recursive: true });
    }
  });

  it("closes the store connection of a worker the watchdog killed once its thread ends, and not before", async () => {
    // `terminate()` leaves a Deno `Worker` blocked in `Atomics.wait` until the
    // wait ends, so the connection stays open until the test releases it.

    await expectLeftConnectionClosed({}, { heldPastKill: true });
  });

  it("closes the store connection of a `node:worker_threads` worker the watchdog killed once its thread ends", async () => {
    // The kind of thread a pool given a heap limit starts. Its `terminate()`
    // may end the thread inside the wait, which leaves nothing to hold back
    // the close, so only the close is checked.

    await expectLeftConnectionClosed({ heapLimitMb: 512 }, {
      heldPastKill: false,
    });
  });
});
