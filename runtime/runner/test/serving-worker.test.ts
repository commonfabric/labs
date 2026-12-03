/**
 * Runs the serving loop in Workers over a file-backed memory server on this
 * thread, and drives it from client runtimes here: a client's authored
 * commits reach its space's worker through the port, the worker's host's
 * derived commits land in the store through the bridge's sink, and a client
 * reads the result back through its ordinary subscription.
 */

import { expect } from "@std/expect";
import { toFileUrl } from "@std/path";

import { defer } from "@commonfabric/async/defer";
import { Identity } from "@commonfabric/identity";
import { waitForCellValue } from "@commonfabric/integration/wait-for-cell-value";
import { SERVER_EXECUTION_EFFECTS_DOC_ID } from "@commonfabric/memory/v2";
import * as Engine from "@commonfabric/memory/v2/engine";
import * as MemoryV2Server from "@commonfabric/memory/v2/server";
import { withStuckNet } from "@commonfabric/test-support/stuck-net";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { useRealClock } from "@commonfabric/test-support/fake-clock";

import type { JSONSchema } from "../src/builder/types.ts";
import { type Cell, EventDeliveryError, sendEvent } from "../src/cell.ts";
import { exposeGarbageCollector } from "../src/collected-memory.ts";
import {
  ServingWorkerPool,
  type ServingWorkerPoolOptions,
} from "../src/executor/serving-worker-host.ts";
import type { ServingLoopStats } from "../src/executor/stats.ts";
import { ModuleCompilerPool } from "../src/harness/module-compiler-pool.ts";
import { setCompileCacheRuntimeVersionForTesting } from "../src/compilation-cache/cell-cache.ts";
import { readWatermarkSeq } from "../src/executor/watermark-engine.ts";
import { Runtime, type RuntimeOptions } from "../src/runtime.ts";
import { pullFromServer } from "../src/served-read.ts";
import type { MemorySpace } from "../src/storage/interface.ts";
import { EmulatedStorageManager } from "../src/storage/v2-emulate.ts";
import { newSharedServer } from "./memory-v2-test-utils.ts";
import { ArrivalLog, awaitAdmitted } from "./support/serving-waits.ts";

// This file runs on the real clock because it runs the serving loop in a real
// Worker, whose heartbeat timer ticks on the real clock. Auto-advance would run
// the watchdog's timer at once, and it would kill a healthy worker for the
// silence.
useRealClock();

const spaceSigner = await Identity.fromPassphrase("serving worker space");
const space = spaceSigner.did() as MemorySpace;
const otherSigner = await Identity.fromPassphrase("serving worker other space");
const otherSpace = otherSigner.did() as MemorySpace;
const serviceSigner = await Identity.fromPassphrase("serving worker service");
const aliceSigner = await Identity.fromPassphrase("serving worker alice");

// Before any worker starts, as a server does.
exposeGarbageCollector();

const PARENT_PATTERN = `
import { computed, pattern } from "commonfabric";
export default pattern<{ n: number }, { total: number }>(({ n }) => ({
  total: computed(() => n + 1),
}));
`;

/**
 * The result schema a reader demands the parent piece under: it crosses to
 * the computed behind `total`, which is what makes the serving loop derive it.
 */
const TOTAL_SCHEMA = {
  type: "object",
  properties: { total: { type: "number" } },
  required: ["total"],
} as const satisfies JSONSchema;

const BUMP_PATTERN = `
import { handler, pattern, Stream, Writable } from "commonfabric";
const bump = handler<unknown, { value: Writable<number> }>(
  (_event, { value }) => { value.set((value.get() ?? 0) + 1); },
);
export default pattern<
  { value: Writable<number> },
  { value: number; bump: Stream<unknown> }
>(({ value }) => ({ value, bump: bump({ value }) }));
`;

const NAVIGATE_PATTERN = `
import { handler, navigateTo, pattern, Stream, Writable } from "commonfabric";
const Target = pattern<{ label: string }, { label: string }>(
  ({ label }) => ({ label }),
);
const go = handler<unknown, { value: Writable<number> }>(
  (_event, { value }) => {
    value.set((value.get() ?? 0) + 1);
    return navigateTo(Target({ label: "target" }));
  },
);
export default pattern<
  { value: Writable<number> },
  { value: number; go: Stream<unknown> }
>(({ value }) => ({ value, go: go({ value }) }));
`;

const SPIN_PATTERN = `
import { handler, pattern, Stream, Writable } from "commonfabric";
const spin = handler<unknown, { value: Writable<number> }>(
  (_event, _state) => {
    for (;;) {
      // Holds the serving worker's thread for good.
    }
  },
);
const bump = handler<unknown, { value: Writable<number> }>(
  (_event, { value }) => { value.set((value.get() ?? 0) + 1); },
);
export default pattern<
  { value: Writable<number> },
  { value: number; spin: Stream<unknown>; bump: Stream<unknown> }
>(({ value }) => ({ value, spin: spin({ value }), bump: bump({ value }) }));
`;

describe("serving-worker", () => {
  let directory: string;
  let server: MemoryV2Server.Server;
  let sessions: MemoryV2Server.SessionRegistry;
  let worker: ServingWorkerPool;
  let clients: Runtime[];

  /** Each activation's outcome, by space. */
  let activations: ArrivalLog<{ space: string; outcome: string }>;

  /** Each worker taken out of the pool, with its spaces and the cause. */
  let closures: ArrivalLog<{ spaces: readonly string[]; cause: string }>;

  /** Starts the pool under test; a space parks only when a case says so. */
  const start = async (
    over: Partial<ServingWorkerPoolOptions> = {},
  ): Promise<void> => {
    worker = new ServingWorkerPool({
      server,
      identity: serviceSigner,
      apiUrl: new URL(import.meta.url),
      ensureSpaceRoots: false,
      policy: { flushDeadlineMs: 5_000, idleParkMs: 600_000 },
      onActivationSettled: (activated, outcome) =>
        activations.record({ space: activated, outcome }),
      onWorkerClosed: (spaces, cause) => closures.record({ spaces, cause }),
      ...over,
    });
    await worker.ready;
  };

  /** A client runtime in the ON posture, as `alice`. */
  const newClient = (
    over: Pick<RuntimeOptions, "navigateCallback"> = {},
  ): Runtime => {
    const client = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: EmulatedStorageManager.connectTo(server, {
        as: aliceSigner,
      }),
      experimental: { serverExecution: true },
      ...over,
    });
    clients.push(client);
    return client;
  };

  /**
   * Disposes a client and removes its session on `visited` outright: the
   * registry prunes a detached session only lazily, and a space parks idle
   * only once no client session is left.
   */
  const closeClient = async (
    client: Runtime,
    visited: MemorySpace,
  ): Promise<void> => {
    clients = clients.filter((each) => each !== client);
    await client.dispose();
    sessions.remove(visited, client.storageManager.id);
  };

  /** Resolves once `served`'s tenure is active. */
  const activated = (served: MemorySpace): Promise<unknown> =>
    activations.matching((entry) =>
      entry.space === served && entry.outcome === "active"
    );

  /**
   * Starts the parent piece in `served` over `n` from a client that then
   * closes; resolves once the setup has committed.
   */
  const startParent = async (served: MemorySpace, n: number): Promise<void> => {
    const writer = newClient();
    try {
      const parent = await writer.patternManager.compilePattern({
        main: "/main.tsx",
        files: [{ name: "/main.tsx", contents: PARENT_PATTERN }],
      }, { space: served });
      await writer.patternManager.flushCompileCacheWrites();
      const tx = writer.edit();
      const argument = writer.getCell<{ n: number }>(served, "worker-arg");
      argument.withTx(tx).set({ n });
      writer.run(
        tx,
        parent,
        argument,
        writer.getCell<{ total: number }>(served, "worker-result"),
      );
      expect((await tx.commit().settled).error).toBeUndefined();
    } finally {
      await closeClient(writer, served);
    }
  };

  /**
   * Resolves with a client that demands the parent piece's result in
   * `served`, once it reads `total`. The reader runs no pattern, so what it
   * reads is what the serving loop committed.
   */
  const readTotal = async (
    served: MemorySpace,
    total: number,
  ): Promise<Runtime> => {
    const reader = newClient();
    const result = reader.getCell<{ total: number }>(
      served,
      "worker-result",
      TOTAL_SCHEMA,
    );
    await result.sync();
    await waitForCellValue(
      reader,
      result,
      (value: { total: number } | undefined) => value?.total === total,
      { stuckLabel: `the reader's total in ${served} to reach ${total}` },
    );
    return reader;
  };

  /**
   * Starts the piece `source` defines in `space` from `client`, and once the
   * space is served sends one event to the piece's `stream`. Resolves with
   * the worker's own counters just before the send, asked of it, and with
   * the counters this thread holds when the wave commit covering the first
   * commit matching `input` is admitted, which is what the health route
   * would answer then.
   */
  const countersAroundInput = async (
    client: Runtime,
    source: string,
    stream: string,
    input: (notice: MemoryV2Server.AdmittedCommitNotice) => boolean,
  ): Promise<{ before: ServingLoopStats; atCover: ServingLoopStats }> => {
    const compiled = await client.patternManager.compilePattern({
      main: "/main.tsx",
      files: [{ name: "/main.tsx", contents: source }],
    }, { space });
    const argument: Cell<{ value: number }> = client.getCell(
      space,
      `${stream}-arg`,
      undefined,
    );
    const result = client.getCell<Record<string, unknown>>(
      space,
      `${stream}-result`,
      compiled.resultSchema,
    );
    await argument.sync();
    await result.sync();
    const seed = client.edit();
    argument.withTx(seed).set({ value: 0 });
    expect((await seed.commit().settled).error).toBeUndefined();
    const run = client.edit();
    client.run(run, compiled, argument, result);
    expect((await run.commit().settled).error).toBeUndefined();
    const engine = await server.engineForSpace(space);
    const startedSeq = Engine.serverSeq(engine);
    const cancelDemand = result.sink(() => {});
    const covered = defer<ServingLoopStats>();
    let inputSeq: number | undefined;
    let atCover: ServingLoopStats | undefined;
    const unwatch = server.watchAdmittedCommits((notice) => {
      if (notice.space !== space || atCover !== undefined) return;
      if (inputSeq === undefined) {
        if (input(notice)) inputSeq = notice.seq;
      } else if (readWatermarkSeq(engine) >= inputSeq) {
        atCover = worker.stats();
        covered.resolve(atCover);
      }
    });
    try {
      await activated(space);
      await awaitAdmitted(server, () => readWatermarkSeq(engine) >= startedSeq);
      const before = await worker.requestStats();
      sendEvent(result.key(stream), {});
      return {
        before,
        atCover: await withStuckNet(
          covered.promise,
          "the wave commit covering the input",
        ),
      };
    } finally {
      unwatch();
      cancelDemand();
    }
  };

  /** The holders the derived commits in `served`'s store name. */
  const derivedHolders = async (served: MemorySpace): Promise<Set<string>> => {
    const engine = await server.engineForSpace(served);
    const rows = engine.database.prepare(
      `SELECT holder FROM "commit" WHERE class = 'derived'`,
    ).all() as { holder: string }[];
    return new Set(rows.map((row) => row.holder));
  };

  beforeEach(async () => {
    directory = await Deno.makeTempDir({ prefix: "serving-worker-" });
    sessions = new MemoryV2Server.SessionRegistry();
    server = newSharedServer({
      subscriptionRefreshDelayMs: 0,
      store: toFileUrl(`${directory}/`),
      sessions,
    });
    clients = [];
    activations = new ArrivalLog();
    closures = new ArrivalLog();
  });

  afterEach(async () => {
    await worker.close();
    for (const client of clients) await client.dispose();
    await server.close();
    await Deno.remove(directory, { recursive: true });
  });

  it("derives a client's authored input in the worker and settles the client past it", async () => {
    await start();
    const client = newClient();
    const parent = await client.patternManager.compilePattern({
      main: "/main.tsx",
      files: [{ name: "/main.tsx", contents: PARENT_PATTERN }],
    }, { space });
    const argument: Cell<{ n: number }> = client.getCell(
      space,
      "worker-arg",
      undefined,
    );
    const result = client.getCell<{ total: number }>(
      space,
      "worker-result",
      parent.resultSchema,
    );
    await argument.sync();
    await result.sync();
    const seed = client.edit();
    argument.withTx(seed).set({ n: 41 });
    expect((await seed.commit().settled).error).toBeUndefined();
    const run = client.edit();
    client.run(run, parent, argument, result);
    expect((await run.commit().settled).error).toBeUndefined();
    const engine = await server.engineForSpace(space);
    const authoredSeq = Engine.serverSeq(engine);
    // The client's subscription is the demand the worker's loop derives for.
    // The client reads its own speculative value at once; the worker's
    // derivation shows as the watermark passing the client's input.
    const cancelDemand = result.sink(() => {});
    try {
      await activated(space);
      await awaitAdmitted(
        server,
        () => readWatermarkSeq(engine) >= authoredSeq,
      );
      await waitForCellValue(
        client,
        result.key("total"),
        (total: number | undefined) => total === 42,
        { stuckLabel: "the client's total to reach 42" },
      );
    } finally {
      cancelDemand();
    }

    // The derived commits are the worker's: held under a lease whose
    // holder names the service identity, through the store this thread's
    // server owns.
    const holders = await derivedHolders(space);
    expect(holders.size).toBe(1);
    for (const holder of holders) {
      expect(holder.startsWith(`${serviceSigner.did()}#`)).toBe(true);
    }
    const stats = await worker.requestStats();
    expect(stats.activeSpaces).toBe(1);
    expect(stats.derivedCommits).toBeGreaterThanOrEqual(1);
    expect(stats.workers).toMatchObject({ serving: 1, started: 1 });
  });

  it("holds counters on this thread that count an event by the time the wave commit covering it lands", async () => {
    await start();
    const { before, atCover } = await countersAroundInput(
      newClient(),
      BUMP_PATTERN,
      "bump",
      (notice) => (notice.eventAppends?.length ?? 0) > 0,
    );

    expect(atCover.events.appended).toBe(1);
    expect(atCover.events.processed).toBe(1);
    // The append is an authored commit, which the same drain counts.
    expect(atCover.authoredSeen).toBeGreaterThan(before.authoredSeen);
    // The counters post updates the last full copy rather than replacing it.
    expect(atCover.activeSpaces).toBe(1);
  });

  it("holds counters on this thread that count an effect ack by the time the wave commit covering it lands", async () => {
    await start();
    // The client enacts the served navigation and acks it with an authored
    // write to its own effects instance.
    const { before, atCover } = await countersAroundInput(
      newClient({ navigateCallback: () => {} }),
      NAVIGATE_PATTERN,
      "go",
      (notice) =>
        notice.class === "authored" &&
        notice.writes.some((write) =>
          write.id === SERVER_EXECUTION_EFFECTS_DOC_ID
        ),
    );

    expect(atCover.effectAcks).toBeGreaterThan(before.effectAcks);
  });

  it("reports the memory of each worker's isolate after a collection, which leaves out what this thread holds", async () => {
    await start({ spareWorkers: 1 });
    const size = 64 * 1024 * 1024;
    const [before] = await worker.collectedMemory();
    expect(before.heapUsed).toBeGreaterThan(0);
    expect(before.spaces).toEqual([]);
    const held = new Uint8Array(size);
    const [during] = await worker.collectedMemory();
    expect(during.external - before.external).toBeLessThan(size);
    expect(held.length).toBe(size);
  });

  it("writes the sampling heap profile of each worker's isolate with the spaces placed on it", async () => {
    await start();
    await startParent(space, 1);
    await readTotal(space, 2);

    const profiles = await worker.heapProfiles(directory);
    expect(profiles.map((each) => each.spaces)).toEqual([[space]]);
    const [{ outcome }] = profiles;
    if (!("path" in outcome)) throw new Error(outcome.error);
    expect(outcome.path.startsWith(`${directory}/heap-`)).toBe(true);
    expect(outcome.path.endsWith(".heapprofile")).toBe(true);
    const profile = JSON.parse(await Deno.readTextFile(outcome.path));
    // The worker has sampled since it started, so its profile holds samples
    // of what serving the space allocated.
    expect(profile.samples.length).toBeGreaterThan(0);
    expect(profile.head.children.length).toBeGreaterThan(0);
    expect(closures.entries).toEqual([]);
    expect(worker.stats().workers).toMatchObject({ serving: 1, failed: 0 });
  });

  it("serves two spaces from a worker each, which commit under a lease holder each", async () => {
    await start();
    await startParent(space, 1);
    await startParent(otherSpace, 10);
    await readTotal(space, 2);
    await readTotal(otherSpace, 11);

    // How many workers started is not pinned: a writer whose session is gone
    // before its space's worker serves leaves that worker nothing to serve,
    // and the reader's visit then starts another.
    const stats = await worker.requestStats();
    expect(stats.workers).toMatchObject({ serving: 2, shared: 0 });
    expect(stats.activeSpaces).toBe(2);
    const holders = await derivedHolders(space);
    const otherHolders = await derivedHolders(otherSpace);
    expect(holders.size).toBe(1);
    expect(otherHolders.size).toBe(1);
    expect([...holders][0]).not.toBe([...otherHolders][0]);
    const placed = await worker.collectedMemory();
    expect(placed.map((each) => each.spaces).sort()).toEqual(
      [[space], [otherSpace]].sort(),
    );
  });

  it("ends a worker whose heap reaches its limit while it serves, alone, and leaves its space unplaced until a commit names it", async () => {
    const workerModule = new URL(
      "./fixtures/serving-worker-that-grows.ts",
      import.meta.url,
    );
    workerModule.searchParams.set("marker", `${directory}/grew`);
    await start({ workerModule, heapLimitMb: 160, watchdogIntervalMs: 200 });

    // The first worker's heap grows as soon as it is told of the space, before
    // it derives anything, and stops at its limit with the worker's timers
    // still posting heartbeats.
    await startParent(space, 1);
    await closures.matching((entry) =>
      entry.cause === "failed" && entry.spaces.includes(space)
    );

    // A session on the space does not place it again, during the wait that
    // follows a failed worker or after it.
    const writer = newClient();
    const argument = writer.getCell<{ n: number }>(space, "worker-arg");
    await argument.sync();
    await worker.accessForTestingOnly.waiting.get(space)?.resumed;
    expect(worker.stats().workers).toMatchObject({
      serving: 0,
      started: 1,
      failed: 1,
      heapLimited: 1,
      heapStopped: 1,
    });

    // A commit does, and the total the reader reads is the fresh worker's.
    const tx = writer.edit();
    argument.withTx(tx).set({ n: 2 });
    expect((await tx.commit().settled).error).toBeUndefined();
    await readTotal(space, 3);
    expect(worker.stats().workers).toMatchObject({
      serving: 1,
      started: 2,
      failed: 1,
      heapStopped: 0,
    });
  });

  it("answers a read of the space a worker ended at its heap limit left unplaced with what the store holds and the `unserved` mark, and a read once a commit places it again with the fresh worker's settle", async () => {
    const workerModule = new URL(
      "./fixtures/serving-worker-that-grows.ts",
      import.meta.url,
    );
    workerModule.searchParams.set("marker", `${directory}/grew`);
    await start({ workerModule, heapLimitMb: 160, watchdogIntervalMs: 200 });
    await startParent(space, 1);
    await closures.matching((entry) =>
      entry.cause === "failed" && entry.spaces.includes(space)
    );

    // The space is left unplaced, so no loop will ever settle a read of it:
    // the read returns at the mark rather than waiting.
    const reader = newClient();
    const argument = reader.getCell<{ n: number }>(space, "worker-arg");
    await argument.sync();
    expect(
      await withStuckNet(
        pullFromServer(reader, argument),
        "the read of the unplaced space",
      ),
    ).toEqual({ outcome: "unserved", reason: "heap-limit" });
    expect(argument.get()).toEqual({ n: 1 });
    expect(worker.stats().workers).toMatchObject({
      serving: 0,
      heapStopped: 1,
    });

    // A commit places it again, and the same reader's read then settles on
    // the fresh worker's derivation, reaching it through its subscription.
    const writer = newClient();
    const written = writer.getCell<{ n: number }>(space, "worker-arg");
    await written.sync();
    const tx = writer.edit();
    written.withTx(tx).set({ n: 2 });
    expect((await tx.commit().settled).error).toBeUndefined();
    const result = reader.getCell<{ total: number }>(
      space,
      "worker-result",
      TOTAL_SCHEMA,
    );
    await result.sync();
    expect(
      await withStuckNet(
        pullFromServer(reader, result),
        "the read of the space placed again",
      ),
    ).toEqual({ outcome: "settled" });
    await waitForCellValue(
      reader,
      result,
      (value: { total: number } | undefined) => value?.total === 3,
      { stuckLabel: "the reader's total to reach 3 once the space is served" },
    );
  });

  it("writes the error as the consequence of the event whose handler ran past the watchdog, runs that handler on no later worker, and runs the space's next event", async () => {
    // The handler never returns, so its worker sends nothing more until the
    // watchdog ends it, six one-second intervals after its last message. The
    // space's next worker is placed for the events still pending in its
    // store: that one, and one for another handler sent after it. The sender
    // sends without an echo, as `cf piece call` does, so the handlers run in a
    // worker and nowhere else, and the sender's commit callbacks report what
    // each served handling came to.
    await start({
      watchdogIntervalMs: 1_000,
      policy: {
        flushDeadlineMs: 5_000,
        idleParkMs: 600_000,
        failureParkBackoffBaseMs: 0,
      },
    });
    const writer = newClient();
    const compiled = await writer.patternManager.compilePattern({
      main: "/main.tsx",
      files: [{ name: "/main.tsx", contents: SPIN_PATTERN }],
    }, { space });
    await writer.patternManager.flushCompileCacheWrites();
    const setup = writer.edit();
    const argument = writer.getCell<{ value: number }>(space, "spin-arg");
    argument.withTx(setup).set({ value: 0 });
    writer.run(
      setup,
      compiled,
      argument,
      writer.getCell<Record<string, unknown>>(space, "spin-result"),
    );
    expect((await setup.commit().settled).error).toBeUndefined();
    await closeClient(writer, space);

    const sender = newClient();
    const result = sender.getCell<Record<string, unknown>>(
      space,
      "spin-result",
      compiled.resultSchema,
    );
    await result.sync();
    const failures = () =>
      closures.count((entry) =>
        entry.cause === "failed" && entry.spaces.includes(space)
      );
    const endedAgain = new Promise<"ended again">((resolve) => {
      const stop = closures.edge(() => {
        if (failures() < 2) return;
        stop();
        resolve("ended again");
      });
    });
    /** Sends to `stream`, and resolves with what its handling came to. */
    const send = (stream: string): Promise<unknown> => {
      const handled = defer<unknown>();
      sendEvent(result.key(stream), {}, (tx) => {
        const status = tx.status();
        handled.resolve(
          status.status === "error" ? status.error : status.status,
        );
      }, { echo: false });
      return handled.promise;
    };
    const spun = send("spin");
    const bumped = send("bump");

    const outcome = await withStuckNet(
      Promise.race([Promise.all([spun, bumped]), endedAgain]),
      "the events' handling, or a second worker ended",
    );
    expect(outcome).not.toBe("ended again");
    const [spin, bump] = outcome as unknown[];
    expect(spin).toBeInstanceOf(EventDeliveryError);
    expect((spin as EventDeliveryError).kind).toBe("errored");
    expect((spin as EventDeliveryError).reason).toContain("watchdog");
    expect(bump).toBe("done");
    expect(failures()).toBe(1);
  });

  it("compiles a program two spaces' workers recompile after a runtime version change once, in the process's compile workers", async () => {
    let compiles = 0;
    let compileWorkersStarted = 0;
    class CountedPool extends ModuleCompilerPool {
      override compile(request: Parameters<ModuleCompilerPool["compile"]>[0]) {
        compiles += 1;
        return super.compile(request);
      }
    }
    const compiler = new CountedPool(1, () => {
      compileWorkersStarted += 1;
      return new Worker(
        new URL("../src/harness/compile-worker.ts", import.meta.url),
        { type: "module" },
      );
    });
    try {
      await start({
        moduleCompiler: compiler,
        compileCacheDir: `${directory}/compiled`,
      });
      // The writers store the closure compiled under an earlier release's
      // version, so each space's worker recompiles its stored source, as
      // every space does once after a deploy.
      const restore = setCompileCacheRuntimeVersionForTesting(
        "an-earlier-release",
      );
      try {
        await startParent(space, 1);
        await startParent(otherSpace, 10);
      } finally {
        restore();
      }
      await readTotal(space, 2);
      await readTotal(otherSpace, 11);

      const stats = await worker.requestStats();
      expect(stats.workers).toMatchObject({ serving: 2, shared: 0 });
      expect(compiles).toBe(1);
      expect(compileWorkersStarted).toBe(1);
    } finally {
      compiler.close();
    }
  });

  it("serves two spaces from one worker under `maxWorkers: 1`", async () => {
    await start({ maxWorkers: 1 });
    await startParent(space, 1);
    await startParent(otherSpace, 10);
    await readTotal(space, 2);
    await readTotal(otherSpace, 11);

    const stats = await worker.requestStats();
    expect(stats.workers.serving).toBe(1);
    expect(stats.workers.shared).toBeGreaterThanOrEqual(1);
    expect(stats.activeSpaces).toBe(2);
    const placed = await worker.collectedMemory();
    expect(placed.map((each) => [...each.spaces].sort())).toEqual([
      [space, otherSpace].sort(),
    ]);
  });

  it("closes a space's worker once the space has parked with no runtime kept, and serves the space's next visit from a fresh one", async () => {
    await start({
      policy: {
        flushDeadlineMs: 5_000,
        idleParkMs: 250,
        parkedRuntimeRetentionMs: 0,
      },
    });
    await startParent(space, 1);
    const first = await readTotal(space, 2);
    const engine = await server.engineForSpace(space);
    const [holder] = await derivedHolders(space);
    await closeClient(first, space);

    expect(await closures.matching((entry) => entry.cause === "retired"))
      .toEqual({ spaces: [space], cause: "retired" });
    expect(engine.executionLeases.holderOf(space)).toBeUndefined();
    expect(worker.stats().workers).toMatchObject({ serving: 0, retired: 1 });
    // The closed worker's counters stay in the pool's.
    expect(worker.stats().derivedCommitsBySpace[space]).toBeGreaterThanOrEqual(
      1,
    );

    const writer = newClient();
    const argument = writer.getCell<{ n: number }>(space, "worker-arg");
    await argument.sync();
    const tx = writer.edit();
    argument.withTx(tx).set({ n: 20 });
    expect((await tx.commit().settled).error).toBeUndefined();
    await readTotal(space, 21);
    expect(worker.stats().workers.serving).toBe(1);
    const holders = await derivedHolders(space);
    expect(holders.size).toBe(2);
    expect(holders.has(holder)).toBe(true);
  });
});
