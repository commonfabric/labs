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

import { SpaceServer } from "../../src/executor/space-server.ts";
import { emptyServingLoopStats } from "../../src/executor/stats.ts";
import type { WaveCommitRejection } from "../../src/executor/wave.ts";
import { Runtime } from "../../src/runtime.ts";
import { EmulatedStorageManager } from "../../src/storage/v2-emulate.ts";
import { newSharedServer } from "../memory-v2-test-utils.ts";

const owner = await Identity.fromPassphrase("unencodable write owner");
const service = await Identity.fromPassphrase("unencodable write service");
const space = owner.did();
const stream = { id: "of:unencodable-write-stream" as const, path: [] };
const sidecar = streamEntriesDocId(stream) as `of:${string}`;
const recordId = "of:unencodable-write-record";
const counterId = "of:unencodable-write-counter";
const waveLogger = getLogger("wave-accumulator");

/**
 * How many wave commits a case lets the tenure make before it parks the
 * tenure. A served event whose refusal requeues it reruns in every wave, so
 * this bounds what such a case can run; the cases here need a handful.
 */
const WAVE_COMMIT_BOUND = 20;

/** Drain transport and scheduler work while positive-delay timers stay fixed. */
async function settle<T>(operation: Promise<T>): Promise<T> {
  await clock.settle();
  return await operation;
}

/** How many times the wave accumulator has warned of a rejected commit. */
function rejectedCommitWarnings(): number {
  return waveLogger.countsByKey["wave-commit-rejected"]?.warn ?? 0;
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
   * Opens a tenure whose one stream's handler writes a record keyed by
   * `key`, or, for an event whose payload is `{ count: true }`, increments a
   * counter instead. Returns what a case reads back.
   */
  async function openFixture(key: string) {
    const engine = await server.engineForSpace(space);
    await settle(
      server.writeDocument(space, SERVER_EXECUTION_WATERMARK_DOC_ID, {
        seq: 1,
      }),
    );
    const stats = emptyServingLoopStats();
    // Each rejection, with the document its failed operation writes.
    const rejections: Array<WaveCommitRejection & { failedId?: string }> = [];
    let waveCommits = 0;
    let bounded = false;
    serving = new SpaceServer({
      space,
      server,
      engine,
      serviceIdentity: service.did(),
      ensureSpaceRoots: false,
      localSeqRef: { value: 0 },
      stats,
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
          const result = await sink.commitWave(batch);
          if (result.error !== undefined) {
            const failed = result.error.failedOperation === undefined
              ? undefined
              : batch.operations[result.error.failedOperation];
            rejections.push({
              ...result.error,
              ...(failed !== undefined && "id" in failed
                ? { failedId: failed.id }
                : {}),
            });
          }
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
            record.withTx(tx).set({ [key]: 1 });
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
          actingSession: "session:unencodable-write-actor",
          capabilityRef: "cap:unencodable-write",
          sessionId: "session:unencodable-write-delivery",
          localSeq: ++localSeq,
        }));
      },
      async drain() {
        for (const notice of notices.splice(0)) active.enqueueCommit(notice);
        await clock.settle();
      },
    };
  }

  describe("given an event whose write holds a record key past the codec's limit", () => {
    it("rejects one wave commit, records that event as needing attention, and commits the event beside it", async () => {
      const fixture = await openFixture("k".repeat(1025));
      const warningsBefore = rejectedCommitWarnings();

      await fixture.admit("refused", {});
      await fixture.admit("counted", { count: true });
      await fixture.drain();

      expect(fixture.bounded).toBe(false);
      expect(fixture.rejections.map(({ name }) => name)).toEqual([
        "UnencodableValueError",
      ]);
      expect(fixture.rejections[0].failedId).toBe(recordId);
      expect(rejectedCommitWarnings() - warningsBefore).toBe(1);
      expect(fixture.entry("refused")).toMatchObject({
        consequenced: true,
        status: "needs-attention",
        attention: { phase: "commit-finalization" },
      });
      expect(fixture.entry("counted")?.consequenced).toBe(true);
      expect(fixture.entry("counted")?.status).toBeUndefined();
      expect(fixture.stored(counterId)).toBe(1);
      expect(fixture.stored(recordId)).toBeUndefined();
      expect(fixture.stats.events.needsAttention.byPhase).toMatchObject({
        "commit-finalization": 1,
      });
    });
  });

  describe("given an event whose write holds a record key at the codec's limit", () => {
    it("commits both events in one wave without a rejection", async () => {
      const key = "k".repeat(1024);
      const fixture = await openFixture(key);

      await fixture.admit("keyed", {});
      await fixture.admit("counted", { count: true });
      await fixture.drain();

      expect(fixture.rejections).toEqual([]);
      expect(fixture.entry("keyed")?.consequenced).toBe(true);
      expect(fixture.entry("keyed")?.status).toBeUndefined();
      expect(fixture.stored(recordId)).toEqual({ [key]: 1 });
      expect(fixture.stored(counterId)).toBe(1);
      expect(fixture.stats.events.needsAttention.total).toBe(0);
    });
  });
});
