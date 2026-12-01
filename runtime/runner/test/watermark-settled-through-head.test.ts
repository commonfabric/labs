/**
 * `waitForSettledThroughHead()`: a client that knows only the store's head
 * settles on a quiet space, where the head is the serving loop's own
 * watermark write and W rests below it.
 */

import { expect } from "@std/expect";
import { Identity } from "@commonfabric/identity";
import type { MemorySpace } from "@commonfabric/memory/interface";
import type * as MemoryV2Server from "@commonfabric/memory/v2/server";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { useRealClock } from "@commonfabric/test-support/fake-clock";
import type { ServingLoopHandle } from "../src/executor/serving-worker-host.ts";
import {
  type ServingMemoryServer,
  startServingMemoryServer,
} from "../src/executor/serving-memory-server.deno.ts";
import {
  SERVER_EXECUTION_WATERMARK_DOC_ID,
  waitForSettled,
  waitForSettledThroughHead,
} from "../src/executor/watermark.ts";
import { readWatermarkSeq } from "../src/executor/watermark-engine.ts";
import { Runtime } from "../src/runtime.ts";
import { EmulatedStorageManager } from "../src/storage/v2-emulate.ts";

// This file runs on the real clock because it runs the serving loop in a real
// Worker, whose heartbeat timer ticks on the real clock. Auto-advance would run
// the watchdog's timer at once, and it would kill a healthy worker for the
// silence.
useRealClock();

const space = (await Identity.fromPassphrase("settled through head space"))
  .did() as MemorySpace;
const serviceSigner = await Identity.fromPassphrase(
  "settled through head service",
);
const aliceSigner = await Identity.fromPassphrase("settled through head alice");

describe("waitForSettledThroughHead()", () => {
  let serving: ServingMemoryServer;
  let server: MemoryV2Server.Server;
  let host: ServingLoopHandle;
  let manager: EmulatedStorageManager;
  let runtime: Runtime;

  beforeEach(async () => {
    serving = await startServingMemoryServer({
      apiUrl: new URL(import.meta.url),
      serviceIdentity: serviceSigner,
      policy: { flushDeadlineMs: 5_000, idleParkMs: 600_000 },
    });
    ({ server, host } = serving);
    manager = EmulatedStorageManager.connectTo(server, { as: aliceSigner });
    runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: manager,
      experimental: { serverExecution: true },
    });
  });

  afterEach(async () => {
    await runtime.dispose();
    await manager.close();
    await host.close();
    await serving.close();
  });

  /** Commits one authored write and returns the store's sequence after it. */
  const authoredWrite = async (n: number): Promise<number> => {
    const cell = runtime.getCell<{ n: number }>(
      space,
      "settled-through-head-arg",
      undefined,
    );
    await cell.sync();
    const tx = runtime.edit();
    cell.withTx(tx).set({ n });
    expect((await tx.commit().settled).error).toBeUndefined();
    return await runtime.storageManager.open(space).serverHeadSeq!();
  };

  it("resolves on a quiet space whose head is the loop's own watermark write", async () => {
    const authoredSeq = await authoredWrite(1);
    await waitForSettled(runtime, space, authoredSeq);
    const engine = await server.engineForSpace(space);
    const head = await runtime.storageManager.open(space).serverHeadSeq!();
    // The scenario: W covers the authored commit and rests below the head,
    // which is the watermark write itself.
    expect(readWatermarkSeq(engine)).toBeGreaterThanOrEqual(authoredSeq);
    expect(readWatermarkSeq(engine)).toBeLessThan(head);
    const revision = engine.database.prepare(
      `SELECT commit_seq FROM revision WHERE id = :id ORDER BY seq DESC LIMIT 1`,
    ).get({ id: SERVER_EXECUTION_WATERMARK_DOC_ID }) as { commit_seq: number };
    expect(revision.commit_seq).toBe(head);
    await waitForSettledThroughHead(runtime, space, head);
  });

  it("waits for the serving loop to react to an authored commit at the head", async () => {
    const authoredSeq = await authoredWrite(2);
    await waitForSettledThroughHead(runtime, space, authoredSeq);
    const engine = await server.engineForSpace(space);
    expect(readWatermarkSeq(engine)).toBeGreaterThanOrEqual(authoredSeq);
  });

  it("bounds the authored sequence by the captured head", async () => {
    const head = await authoredWrite(1);
    await waitForSettled(runtime, space, head);
    const later = await authoredWrite(2);
    expect(later).toBeGreaterThan(head);
    const authored = await runtime.storageManager.open(space)
      .serverAuthoredSeq!(head);
    expect(authored).toBeGreaterThan(0);
    expect(authored).toBeLessThanOrEqual(head);
    expect(await runtime.storageManager.open(space).serverAuthoredSeq!(0)).toBe(
      0,
    );
  });

  it("keeps waiting when a watermark revision follows an uncovered authored commit", async () => {
    const subscribed = Promise.withResolvers<void>();
    let fire: (value: { seq: number }) => void = () => {};
    let cancels = 0;
    const client = {
      storageManager: {
        open: () => ({
          serverAuthoredSeq: (head: number) => {
            expect(head).toBe(43);
            return Promise.resolve(42);
          },
          replica: { confirmedDocumentSeq: () => 43 },
        }),
      },
      getCellFromLink: () => ({
        sink: (callback: typeof fire) => {
          fire = callback;
          callback({ seq: 41 });
          subscribed.resolve();
          return () => {
            cancels++;
          };
        },
      }),
    } as unknown as Runtime;
    const waiting = waitForSettledThroughHead(client, space, 43);
    await subscribed.promise;
    expect(cancels).toBe(0);
    fire({ seq: 42 });
    await waiting;
    expect(cancels).toBe(1);
  });

  it("resolves across a bookkeeping tail longer than one commit", async () => {
    const client = {
      storageManager: {
        open: () => ({ serverAuthoredSeq: () => Promise.resolve(41) }),
      },
      getCellFromLink: () => ({
        sink: (callback: (value: { seq: number }) => void) => {
          callback({ seq: 41 });
          return () => {};
        },
      }),
    } as unknown as Runtime;
    await waitForSettledThroughHead(client, space, 50);
  });

  it("rejects with the reason of the signal it is given, and cancels its subscription, once that signal aborts", async () => {
    const subscribed = Promise.withResolvers<void>();
    let cancels = 0;
    const client = {
      storageManager: {
        open: () => ({ serverAuthoredSeq: () => Promise.resolve(42) }),
      },
      getCellFromLink: () => ({
        sink: (callback: (value: { seq: number }) => void) => {
          callback({ seq: 41 });
          subscribed.resolve();
          return () => {
            cancels++;
          };
        },
      }),
    } as unknown as Runtime;
    const unserved = new AbortController();
    const waiting = waitForSettledThroughHead(
      client,
      space,
      43,
      unserved.signal,
    );
    await subscribed.promise;
    expect(cancels).toBe(0);

    const reason = new Error("no serving loop serves the space");
    unserved.abort(reason);

    await expect(waiting).rejects.toBe(reason);
    expect(cancels).toBe(1);
  });

  it("rejects with the reason of a signal aborted before it is called, and subscribes to nothing", async () => {
    const client = {
      storageManager: {
        open: () => ({ serverAuthoredSeq: () => Promise.resolve(42) }),
      },
      getCellFromLink: () => {
        throw new Error("must not subscribe");
      },
    } as unknown as Runtime;
    const reason = new Error("no serving loop serves the space");

    await expect(
      waitForSettledThroughHead(client, space, 43, AbortSignal.abort(reason)),
    ).rejects.toBe(reason);
  });

  it("does not subscribe when the server does not advertise serving", async () => {
    const client = {
      storageManager: {
        open: () => ({ serverAuthoredSeq: () => Promise.resolve(undefined) }),
      },
      getCellFromLink: () => {
        throw new Error("must not subscribe");
      },
    } as unknown as Runtime;
    await waitForSettledThroughHead(client, space, 50);
  });
});
