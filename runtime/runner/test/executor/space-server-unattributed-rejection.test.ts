import { expect } from "@std/expect";
import { Identity } from "@commonfabric/identity";
import { getLogger } from "@commonfabric/logger";
import {
  getServerExecutionConfig,
  SERVER_EXECUTION_WATERMARK_DOC_ID,
  setServerExecutionConfig,
  streamEntriesDocId,
  type StreamEventEntry,
  type StreamEventsDocValue,
} from "@commonfabric/memory/v2";
import * as Engine from "@commonfabric/memory/v2/engine";
import type * as MemoryServer from "@commonfabric/memory/v2/server";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { clock } from "@commonfabric/test-support/fake-clock";

import { waveCommitFailureResult } from "../../src/executor/engine-wave-sink.ts";
import { SpaceServer } from "../../src/executor/space-server.ts";
import { emptyServingLoopStats } from "../../src/executor/stats.ts";
import type {
  WaveCommitRejection,
  WaveSpaceCommit,
} from "../../src/executor/wave.ts";
import { Runtime } from "../../src/runtime.ts";
import { EmulatedStorageManager } from "../../src/storage/v2-emulate.ts";
import { newSharedServer } from "../memory-v2-test-utils.ts";

const owner = await Identity.fromPassphrase("unattributed rejection owner");
const service = await Identity.fromPassphrase("unattributed rejection service");
const space = owner.did();
const stream = { id: "of:unattributed-rejection-stream" as const, path: [] };
const sidecar = streamEntriesDocId(stream) as `of:${string}`;
const recordId = "of:unattributed-rejection-record";
const counterId = "of:unattributed-rejection-counter";
const inputId = "of:unattributed-rejection-input";
const waveLogger = getLogger("wave-accumulator");

/**
 * How many wave commits a case lets the tenure make before it parks the
 * tenure. A served event whose rejection requeues it reruns in every wave, so
 * this bounds what such a case can run; the cases here need a handful.
 */
const WAVE_COMMIT_BOUND = 40;

/** The failed-state budget the tenure holds a delivery failure to. */
const BUDGET_MS = 1_000;

/** Drain transport and scheduler work while positive-delay timers stay fixed. */
async function settle<T>(operation: Promise<T>): Promise<T> {
  await clock.settle();
  return await operation;
}

/** How many times the wave accumulator has withdrawn units to isolate a
 * rejection. */
function isolationWarnings(): number {
  return waveLogger.countsByKey["wave-commit-isolating"]?.warn ?? 0;
}

/** Whether `batch` is a home batch that writes the record document. */
function writesRecord(batch: WaveSpaceCommit): boolean {
  return batch.home &&
    batch.operations.some((operation) =>
      "id" in operation && operation.id === recordId
    );
}

describe("SpaceServer", () => {
  let server: MemoryServer.Server;
  let serving: SpaceServer | undefined;
  let previousServerExecution: boolean;

  beforeEach(() => {
    previousServerExecution = getServerExecutionConfig();
    setServerExecutionConfig(true);
    server = newSharedServer({ subscriptionRefreshDelayMs: "manual" });
  });

  afterEach(async () => {
    try {
      if (serving !== undefined) await settle(serving.park("test-teardown"));
      await settle(server.close());
    } finally {
      serving = undefined;
      setServerExecutionConfig(previousServerExecution);
    }
  });

  /**
   * Opens a tenure whose one stream's handler writes the record document, or,
   * for an event whose payload is `{ count: true }`, increments a counter
   * instead. `intercept` runs before each batch goes to the sink, and a
   * rejection it returns stands in for the sink's answer. Returns what a case
   * reads back.
   */
  async function openFixture(
    intercept: (
      batch: WaveSpaceCommit,
    ) => Promise<{ error: WaveCommitRejection } | undefined>,
  ) {
    const engine = await server.engineForSpace(space);
    await settle(
      server.writeDocument(space, SERVER_EXECUTION_WATERMARK_DOC_ID, {
        seq: 1,
      }),
    );
    const stats = emptyServingLoopStats();
    const rejections: WaveCommitRejection[] = [];
    let waveCommits = 0;
    let bounded = false;
    let now = 1_000;
    serving = new SpaceServer({
      space,
      server,
      engine,
      serviceIdentity: service.did(),
      ensureSpaceRoots: false,
      localSeqRef: { value: 0 },
      stats,
      policy: {
        deliveryFailureBudgetMs: BUDGET_MS,
        deliveryFailureNow: () => now,
      },
      decorateWaveCommitSink: (sink) => ({
        currentHeads: (space, docs) => sink.currentHeads(space, docs),
        concurrentWritePaths: (space, doc, seq) =>
          sink.concurrentWritePaths(space, doc, seq),
        commitWave: async (batch) => {
          waveCommits++;
          if (waveCommits === WAVE_COMMIT_BOUND) {
            bounded = true;
            void serving!.park("wave-commit-bound");
          }
          const result = await intercept(batch) ??
            await sink.commitWave(batch);
          if (result.error !== undefined) rejections.push(result.error);
          return result;
        },
      }),
      createRuntime: async ({ storeReadThrough }) => {
        const manager = EmulatedStorageManager.connectTo(server, {
          as: service,
        });
        if (storeReadThrough !== undefined) {
          manager.installStoreReadThrough(space, storeReadThrough);
        }
        const runtime = new Runtime({
          apiUrl: new URL(import.meta.url),
          storageManager: manager,
          servingPosture: true,
          experimental: { serverExecution: true },
        });
        const record = runtime.getCellFromLink<Record<string, number>>({
          space,
          id: recordId,
          scope: "space",
          path: [],
        });
        const counter = runtime.getCellFromLink<number>({
          space,
          id: counterId,
          scope: "space",
          path: [],
        });
        await record.sync();
        await counter.sync();
        await runtime.getCellFromLink({ space, ...stream, scope: "space" })
          .sync();
        await runtime.getCellFromLink({
          space,
          id: sidecar,
          scope: "space",
          path: [],
        }).sync();
        runtime.scheduler.addEventHandler((tx, event) => {
          if ((event as { count?: boolean } | undefined)?.count === true) {
            const cell = counter.withTx(tx);
            cell.set((cell.get() ?? 0) + 1);
          } else {
            record.withTx(tx).set({ written: 1 });
          }
        }, { space, ...stream, scope: "space" });
        return {
          runtime,
          dispose: async () => {
            await runtime.dispose();
            await manager.close();
          },
        };
      },
    });
    expect(await settle(serving.activate())).toBe(true);
    await clock.settle();
    const notices: MemoryServer.AdmittedCommitNotice[] = [];
    server.setServerExecutionObserver({
      commitAdmitted: (notice) => notices.push(notice),
    });
    const active = serving;
    let localSeq = 0;
    /** Feeds the tenure every commit the store admits, its own included,
     * until a feed admits nothing more. */
    const drain = async () => {
      while (notices.length > 0) {
        for (const notice of notices.splice(0)) active.enqueueCommit(notice);
        await clock.settle();
      }
    };
    return {
      stats,
      rejections,
      get bounded() {
        return bounded;
      },
      entry(eventId: string): StreamEventEntry | undefined {
        return ((Engine.read(engine, { id: sidecar })?.value as
          | StreamEventsDocValue
          | undefined)?.entries ?? []).find((entry) =>
            entry.eventId === eventId
          );
      },
      stored(id: string): unknown {
        return Engine.read(engine, { id })?.value;
      },
      async admit(eventId: string, payload: Record<string, boolean>) {
        await settle(server.commitDelegatedAppend({
          targetSpace: space,
          targetStream: sidecar,
          targetStreamLink: stream,
          eventId,
          payload,
          actingPrincipal: owner.did(),
          actingSession: "session:unattributed-rejection-actor",
          capabilityRef: "cap:unattributed-rejection",
          sessionId: "session:unattributed-rejection-delivery",
          localSeq: ++localSeq,
        }));
      },
      drain,
      /** Commits an unrelated write to the space, and feeds it to the
       * tenure. */
      async input() {
        await settle(server.writeDocument(space, inputId, { input: 1 }));
        await drain();
      },
      /** Spends the failed-state budget and wakes the tenure for it. */
      async spendBudget() {
        now += BUDGET_MS;
        await clock.tick(BUDGET_MS);
        await drain();
      },
    };
  }

  /** A rejection that names no operation, as the sink makes of an error the
   * store throws untyped. */
  const unattributed = () =>
    waveCommitFailureResult(new Error("injected untyped store failure"));

  describe("given an event whose write the store refuses every time, naming no operation", () => {
    it("ends that event as needing attention once its budget is spent, and commits the event behind it", async () => {
      const fixture = await openFixture((batch) =>
        Promise.resolve(writesRecord(batch) ? unattributed() : undefined)
      );

      await fixture.admit("refused", {});
      await fixture.admit("counted", { count: true });
      await fixture.drain();

      expect(fixture.bounded).toBe(false);
      expect(fixture.entry("refused")?.deliveryDeferral).toMatchObject({
        phase: "commit-finalization",
        failureClass: "unknown",
        state: "failed",
      });
      expect(fixture.entry("counted")?.consequenced).not.toBe(true);

      await fixture.spendBudget();

      expect(fixture.bounded).toBe(false);
      expect(fixture.entry("refused")).toMatchObject({
        consequenced: true,
        status: "needs-attention",
        attention: {
          phase: "commit-finalization",
          failureClass: "unknown",
          code: "delivery-failure-budget-exhausted",
        },
      });
      expect(fixture.stored(recordId)).toBeUndefined();
      expect(fixture.entry("counted")?.consequenced).toBe(true);
      expect(fixture.entry("counted")?.status).toBeUndefined();
      expect(fixture.stored(counterId)).toBe(1);
      expect(fixture.stats.events.needsAttention.byPhase).toMatchObject({
        "commit-finalization": 1,
      });
    });

    it("commits the event ahead of it in the wave they share", async () => {
      const fixture = await openFixture((batch) =>
        Promise.resolve(writesRecord(batch) ? unattributed() : undefined)
      );
      const isolationsBefore = isolationWarnings();

      await fixture.admit("counted", { count: true });
      await fixture.admit("refused", {});
      await fixture.drain();

      expect(fixture.bounded).toBe(false);
      expect(isolationWarnings() - isolationsBefore).toBeGreaterThan(0);
      expect(fixture.entry("counted")?.consequenced).toBe(true);
      expect(fixture.stored(counterId)).toBe(1);
      expect(fixture.entry("refused")?.consequenced).not.toBe(true);
      expect(fixture.entry("refused")?.deliveryDeferral).toMatchObject({
        phase: "commit-finalization",
        state: "failed",
      });
    });
  });

  describe("given an event whose write the store refuses until it is alone in a wave, naming no operation", () => {
    it("retries the event on the next input to the space and commits it, without a notice", async () => {
      // The wave carries the event, the one behind it, and its own watermark
      // write: three refusals take it down to the event alone, which leaves
      // it checkpointed, and an unrelated write to the space wakes the
      // attempt that commits.
      let refusals = 0;
      const fixture = await openFixture((batch) => {
        if (!writesRecord(batch) || refusals === 3) {
          return Promise.resolve(undefined);
        }
        refusals++;
        return Promise.resolve(unattributed());
      });

      await fixture.admit("retried", {});
      await fixture.admit("counted", { count: true });
      await fixture.drain();

      expect(fixture.bounded).toBe(false);
      expect(fixture.entry("retried")?.deliveryDeferral).toMatchObject({
        phase: "commit-finalization",
        failureClass: "unknown",
        state: "failed",
      });

      await fixture.input();

      expect(refusals).toBe(3);
      expect(fixture.entry("retried")?.consequenced).toBe(true);
      expect(fixture.entry("retried")?.status).toBeUndefined();
      expect(fixture.entry("retried")?.deliveryDeferral).toBeUndefined();
      expect(fixture.stored(recordId)).toEqual({ written: 1 });
      expect(fixture.entry("counted")?.consequenced).toBe(true);
      expect(fixture.stored(counterId)).toBe(1);
      expect(fixture.stats.events.needsAttention.total).toBe(0);
    });
  });

  describe("given an event whose write a concurrent commit stales", () => {
    it("requeues the event without isolating it, and commits its replay", async () => {
      let raced = false;
      const fixture = await openFixture(async (batch) => {
        if (writesRecord(batch) && !raced) {
          raced = true;
          await server.writeDocument(space, recordId, { concurrent: 1 });
        }
        return undefined;
      });
      const isolationsBefore = isolationWarnings();

      await fixture.admit("raced", {});
      await fixture.drain();

      expect(raced).toBe(true);
      expect(fixture.rejections.length).toBeGreaterThan(0);
      expect(
        fixture.rejections.every(({ conflictedDocs, staleReads }) =>
          (conflictedDocs?.length ?? 0) + (staleReads?.length ?? 0) > 0
        ),
      ).toBe(true);
      expect(isolationWarnings() - isolationsBefore).toBe(0);
      expect(fixture.bounded).toBe(false);
      expect(fixture.entry("raced")?.consequenced).toBe(true);
      expect(fixture.entry("raced")?.status).toBeUndefined();
      expect(fixture.entry("raced")?.deliveryDeferral).toBeUndefined();
      expect(fixture.stored(recordId)).toEqual({ written: 1 });
      expect(fixture.stats.events.needsAttention.total).toBe(0);
    });
  });
});
