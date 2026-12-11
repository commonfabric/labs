// Server-execution v2 stage D: seal-into-wave, end to end against a real
// Runtime, storage stack, and engine (serving-loop.md §3c–§3d). The
// executable spec model (base/spec-model/server-execution) is the
// semantic oracle for this machinery; the tests here pin the same ruled
// semantics at the implementation layer:
//
// - one abstraction, two destinations: without a destination the commit
//   path is today's, byte for byte (nothing here runs off the flag; the
//   whole existing suite is the OFF-arm witness), and installing one off
//   the flag is refused;
// - unstamped seals are REFUSED at the destination (serving-loop.md §3d,
//   RULED 2026-08-05): every server-side commit path stamps its run
//   context before sealing — no anonymous fallback;
// - the layered view: a later action tx reads an earlier tx's sealed
//   writes through the ordinary read path, and nothing reaches the store
//   until the wave commits — then everything lands as ONE commit;
// - C8a: a superseded pure-derivation write DROPS at the per-doc CAS
//   (counted supersededWrites), the concurrent authored value survives,
//   and a dependent derivation that read the withdrawn write drops with
//   it (never committed blind);
// - C8b/C9: a raced non-re-derivable consequence REQUEUES — never lost
//   (the re-run in a later wave commits it, consequenceOf carries the
//   eventId exactly once across both waves), never doubled — while a
//   commuting consequence REBASES and commits;
// - sealing order: the wave commit preserves seal order, never reorders;
// - identity annotations attach at seal time and ride the wave commit
//   (protocol.md §1), and basis rows land per (action, instance) in the
//   same store transaction (serving-loop.md §3b);
// - DR1/§2: a lease lost mid-wave aborts the wave commit — work sealed
//   under an ended tenure never commits;
// - protocol.md §2b: multi-space seals commit foreign-first, and a
//   foreign failure withholds the home commit;
// - protocol.md §2b, the F1b fix: a foreign space whose engine cannot be
//   resolved withdraws exactly the contributions that sealed into it —
//   the handler requeues, the derivation drops, everything else commits,
//   and no batch is ever built for the failed space.

import { stub } from "@std/testing/mock";
import { expect } from "@std/expect";
import { Identity } from "@commonfabric/identity";
import * as MemoryV2Server from "@commonfabric/memory/v2/server";
import * as Engine from "@commonfabric/memory/v2/engine";
import {
  ExecutionLeaseCycle,
  executionLeaseHolder,
} from "@commonfabric/memory/v2/execution-lease";
import { selectSchedulerBasisRows } from "@commonfabric/memory/v2/scheduler-basis";
import { table } from "@commonfabric/memory/sqlite/schema";
import {
  commitPreconditionValueHash,
  decodeMemoryBoundary,
  resolvePrincipalSessionKey,
  resolveScopeKey,
  SERVER_EXECUTION_EFFECTS_DOC_ID,
  type SessionEffectsDocValue,
  streamEntriesDocId,
  toDirtyKey,
} from "@commonfabric/memory/v2";
import { namesInstancesByDefault } from "../src/builder/instance-name.ts";
import { EmulatedStorageManager } from "../src/storage/v2-emulate.ts";
import * as MemoryV2Client from "@commonfabric/memory/v2/client";
import {
  type Options as StorageOptions,
  type SessionFactory,
  StorageManager,
} from "../src/storage/v2.ts";
import type { Signer } from "@commonfabric/memory/interface";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { clock } from "@commonfabric/test-support/fake-clock";
import { Runtime } from "../src/runtime.ts";
import type { Module, Pattern } from "../src/builder/types.ts";
import type {
  IExtendedStorageTransaction,
  ITransactionSealSink,
  MemorySpace,
  Result,
  SealedCommitVerdict,
  SealedNativeCommit,
  TransactionSealDestination,
} from "../src/storage/interface.ts";
import {
  isAclDocumentWriteRefusal,
  markScopedDefaultSeed,
  requireWaveAcceptance,
  stageSpaceAccessChanges,
  stampWaveRunContext,
  WaveAccumulator,
  type WaveCommitOutcome,
  type WaveCommitRejection,
  type WaveCommitSink,
  waveRunContextOf,
  waveSettlementOf,
} from "../src/executor/wave.ts";
import {
  createChildCellTransaction,
  createDuplicateWorkTransaction,
  createNonReactiveTransaction,
} from "../src/storage/extended-storage-transaction.ts";
import {
  EngineWaveCommitSink,
  waveCommitFailureResult,
} from "../src/executor/engine-wave-sink.ts";
import {
  effectCompletionKeyOf,
  markEffectCompletion,
} from "../src/executor/effect-completion.ts";
import { txToReactivityLog } from "../src/scheduler/reactivity.ts";
import { newSharedServer } from "./memory-v2-test-utils.ts";
import { flushMicrotasks } from "./speculation-intent-test-utils.ts";
import { createTransactionCommitReceipt } from "../src/storage/commit-receipt.ts";
import {
  isStaleReadConflict,
  isStorageTransactionInconsistent,
} from "../src/storage/rejection.ts";

const signer = await Identity.fromPassphrase("executor wave test");
const space = signer.did() as MemorySpace;

describe("stage D seal-into-wave", () => {
  let server: MemoryV2Server.Server;
  let storageManager: EmulatedStorageManager;
  let runtime: Runtime;
  let engine: Engine.Engine;

  const newWave = (options: {
    lease?: ConstructorParameters<typeof WaveAccumulator>[0]["lease"];
    foreignWriteGrant?: ConstructorParameters<
      typeof WaveAccumulator
    >[0]["foreignWriteGrant"];
    spaceAccessAuthority?: ConstructorParameters<
      typeof WaveAccumulator
    >[0]["spaceAccessAuthority"];

    /** The seq the wave opens at, the engine's head when left out. */
    basisSeq?: number;
  } = {}): WaveAccumulator =>
    new WaveAccumulator({
      space,
      basisSeq: options.basisSeq ?? Engine.serverSeq(engine),
      // OFF-arm cardinality 1: the instance keys derive from the
      // runtime's own authenticated session (plan Phase 1 stage E). The
      // accumulator constructs keys via the ONE shared constructor — a
      // test cannot hand it a different format (key-vocabulary.md §4).
      scopeKeyIdentity: {
        principal: signer.did(),
        sessionId: "wave-test-session",
      },
      replicaFor: (s) => storageManager.open(s).replica,
      // The Phase-5 posture, explicitly: these tests exercise the §2b
      // multi-space machinery (foreign-first sequencing, cross-space
      // withdrawal closure) — dark until Phase 5, kept correct here.
      // The serving loop's real accumulators run the DEFAULT ("refuse",
      // RULED 2026-08-14 (c)) — pinned by its own tests below and in
      // executor-serving-loop.test.ts.
      foreignWrites: "accept",
      // Allow-all authority probe unless a test binds the grant arm:
      // these tests exercise the wave MECHANICS (sequencing, carriage
      // completeness, withdrawal closure) against synthetic spaces.
      // The gate's real predicate is pinned by its own arms below and
      // by executor-cross-space.test.ts against the memory server's
      // foreignWriteAuthorityFor.
      foreignWriteGrant: options.foreignWriteGrant ?? (() => true),
      ...(options.lease !== undefined ? { lease: options.lease } : {}),
      ...(options.spaceAccessAuthority !== undefined
        ? { spaceAccessAuthority: options.spaceAccessAuthority }
        : {}),
    });

  const newSink = (): EngineWaveCommitSink =>
    new EngineWaveCommitSink({
      engineFor: () => engine,
      // The derived-envelope admission (protocol.md §2, RULED 2026-08-05)
      // requires the producing session to BE the lease holder's own
      // service session, so the sink commits under the holder identity —
      // exactly the stage-F SpaceServer posture.
      sessionId: executionLeaseHolder(`service:${space}`),
    });

  const stoppedWitnessPiece = async (
    id: string,
    options: { throwOnInstantiation?: number; on?: Runtime } = {},
  ) => {
    const host = options.on ?? runtime;
    let instantiations = 0;
    let lastRunInstantiation = 0;
    const pattern: Pattern = {
      argumentSchema: { type: "object", properties: {} },
      resultSchema: {
        type: "object",
        properties: { witness: { type: "number" } },
      },
      result: {},
      nodes: [{
        module: {
          type: "raw",
          implementation: (...args: unknown[]) => {
            const parentCell = args[4] as {
              key: (name: string) => { set: (value: number) => void };
            };
            instantiations += 1;
            if (instantiations === options.throwOnInstantiation) {
              throw new Error(`witness instantiation ${instantiations} failed`);
            }
            // `parentCell` is bound to `Runner.#startCore()`'s actual
            // transaction. A changing value makes every instantiation
            // contribute a real bookkeeping write instead of being optimized
            // to a no-op.
            parentCell.key("witness").set(instantiations);
            const thisInstantiation = instantiations;
            const action = () => {
              lastRunInstantiation = thisInstantiation;
            };
            return {
              action,
            };
          },
        } as Module,
        inputs: {},
        outputs: {},
      }],
    };
    const tx = host.edit();
    const cell = host.getCell<Record<string, unknown>>(
      space,
      id,
      undefined,
      tx,
    );
    const running = host.runner.run(tx, pattern, {}, cell);
    expect((await tx.commit().settled).error).toBeUndefined();
    await running.pull();
    host.runner.stop(cell);
    return {
      cell,
      instantiations: () => instantiations,
      lastRunInstantiation: () => lastRunInstantiation,
    };
  };

  const routePieceInstantiationWaves = (firstWave: WaveAccumulator) => {
    let destinationWave = firstWave;
    const firstSeal = Promise.withResolvers<void>();
    const recoverySeal = Promise.withResolvers<void>();
    let recoverySeals = 0;
    let sealChain = Promise.resolve();
    runtime.installSealDestination({
      seal: (tx) => {
        const target = destinationWave;
        const sealed = sealChain.then(async () => {
          const result = await target.seal(tx);
          if (
            result.error === undefined &&
            waveSettlementOf(tx) !== undefined &&
            waveRunContextOf(tx)?.actionId.startsWith("piece-instantiate/")
          ) {
            if (target === firstWave) firstSeal.resolve();
            else {
              recoverySeals += 1;
              recoverySeal.resolve();
            }
          }
          return result;
        });
        sealChain = sealed.then(() => undefined, () => undefined);
        return sealed;
      },
    }, {
      runStamper: (tx, info) =>
        stampWaveRunContext(tx, {
          actionId: info.actionId,
          kind: info.kind,
        }),
    });
    return {
      firstSeal: firstSeal.promise,
      recoverySeal: recoverySeal.promise,
      recoverySeals: () => recoverySeals,
      idleSeals: () => sealChain,
      useRecoveryWave: (recoveryWave: WaveAccumulator) => {
        destinationWave = recoveryWave;
      },
    };
  };

  /**
   * A sink that reports every write past a wave's basis as a whole-document
   * write, which nothing can rebase over. Paired with a wave opened at seq 0
   * (`newWave({ basisSeq: 0 })`), every document the wave wrote that the
   * store holds has moved past the basis, by commits the replica holds.
   */
  const wholeDocumentConflictSink = (
    inner: WaveCommitSink,
  ): WaveCommitSink => ({
    currentHeads: (targetSpace, docs) => inner.currentHeads(targetSpace, docs),
    concurrentWritePaths: () => Promise.resolve([[]]),
    commitWave: (batch) => inner.commitWave(batch),
  });

  /** Seed a foreign engine's GENESIS ACL as its first commit (OW31 B4:
   * the sink refuses a foreign data batch into a seq-0/no-ACL engine —
   * INV-13 mirrored on the engine-direct plane — so tests exercising
   * later foreign commits first land the genesis the wave commit step
   * forces in production). */
  const seedGenesisAcl = (
    foreignEngine: Engine.Engine,
    foreignSpace: MemorySpace,
    owner = "did:key:alice",
  ): void => {
    Engine.applyCommit(foreignEngine, {
      sessionId: "test-genesis-session",
      space: foreignSpace,
      principal: foreignSpace,
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: `of:${foreignSpace}`,
          value: { value: { [owner]: "OWNER" } },
        }],
      },
    });
  };

  const liveLease = async (): Promise<ExecutionLeaseCycle> => {
    const cycle = new ExecutionLeaseCycle({
      leases: engine.executionLeases,
      space,
      holder: executionLeaseHolder(`service:${space}`),
    });
    if (!await cycle.acquire()) throw new Error("test lease acquire failed");
    return cycle;
  };

  /**
   * Has the serving replica take the store's state of each of `cells`'
   * documents, commits applied straight to the engine included: the server
   * publishes the space's queued frames, the replica takes them, and a
   * document the replica holds nothing of, which no frame reaches, is loaded.
   * The serving loop does the same before it replays a requeued event whose
   * read a commit staled (§3d's catch-up gate); this fixture has no loop, so
   * a case does it where the loop would have.
   */
  const takeFromStore = async (
    ...cells: { sync(): Promise<unknown> }[]
  ): Promise<void> => {
    await server.flushSessions([space]);
    await storageManager.open(space).pullToServerHead?.();
    for (const cell of cells) await cell.sync();
  };

  /**
   * Replaces the case's server, storage, runtime, and engine with ones over a
   * server that sends each session the commits it owes only when it is told
   * to, so that the case decides when the replica takes a commit.
   */
  const connectToManualServer = async (): Promise<void> => {
    await runtime.dispose();
    await storageManager.close();
    await server.close();
    server = newSharedServer({ subscriptionRefreshDelayMs: "manual" });
    storageManager = EmulatedStorageManager.connectTo(server, { as: signer });
    runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager,
      experimental: { serverExecution: true },
    });
    engine = await server.engineForSpace(space);
  };

  beforeEach(async () => {
    server = newSharedServer();
    storageManager = EmulatedStorageManager.connectTo(server, {
      as: signer,
    });
    runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager,
      experimental: { serverExecution: true },
    });
    engine = await server.engineForSpace(space);
  });

  afterEach(async () => {
    await runtime.dispose();
    await storageManager.close();
    await server.close();
  });

  it("commits one database and requeues another database's event for the next wave", async () => {
    const lease = await liveLease();
    const sink = new EngineWaveCommitSink({
      engineFor: () => engine,
      sessionId: lease.holder,
      sqliteAttachmentsFor: (target, operations, keys) =>
        server.attachWaveCommitSqliteDbs(engine, target, operations, keys),
    });
    const databases = ["first", "second"].map((name) => ({
      id: `of:wave-sqlite-${name}-${crypto.randomUUID()}`,
      tables: { notes: table({ body: "text" }) },
    }));
    const cells = ["first", "second"].map((name) =>
      runtime.getCell<{ value: number }>(space, `wave-sqlite-${name}`)
    );
    await Promise.all(cells.map((cell) => cell.sync()));
    /** Seals the event that writes one row and its companion cell. */
    const write = async (index: number) => {
      const tx = runtime.edit();
      stampWaveRunContext(tx, {
        actionId: `sqlite/${index}`,
        kind: "event-handler",
        eventId: `sqlite-event-${index}`,
      });
      cells[index].withTx(tx).set({ value: index });
      tx.recordSqliteWrite(space, {
        op: "sqlite",
        db: databases[index],
        sql: "INSERT INTO notes (body) VALUES ('filed')",
      });
      expect((await tx.commit().settled).error).toBeUndefined();
    };
    const firstWave = newWave({ lease });
    runtime.installSealDestination(firstWave);
    await write(0);
    await write(1);
    runtime.clearSealDestination();

    const first = await firstWave.commitWave(sink);
    await firstWave.settled();
    expect(first.aborted).toBeUndefined();
    expect(first.committedEventIds).toEqual(["sqlite-event-0"]);
    expect(first.requeuedEventIds).toEqual(["sqlite-event-1"]);
    expect(
      Engine.readState(engine, { id: cells[0].getAsNormalizedFullLink().id }),
    )
      .not.toBeNull();
    expect(
      Engine.readState(engine, { id: cells[1].getAsNormalizedFullLink().id }),
    ).toBeNull();

    await takeFromStore(...cells);
    const secondWave = newWave({ lease });
    runtime.installSealDestination(secondWave);
    await write(1);
    runtime.clearSealDestination();
    const second = await secondWave.commitWave(sink);
    await secondWave.settled();
    expect(second.aborted).toBeUndefined();
    expect(second.committedEventIds).toEqual(["sqlite-event-1"]);
    expect(second.requeuedEventIds).toEqual([]);
    for (const db of databases) {
      const { attachments, detach } = server.attachWaveCommitSqliteDbs(
        engine,
        space,
        [{ op: "sqlite", db, sql: "SELECT body FROM notes" }],
        new Map([[0, "space"]]),
      );
      try {
        const alias = attachments.get(db.id)!;
        expect(
          engine.database.prepare(`SELECT body FROM "${alias}".notes`).all(),
        )
          .toEqual([{ body: "filed" }]);
      } finally {
        detach();
      }
    }
  });

  it("refuses a seal destination off the flag", async () => {
    const offManager = EmulatedStorageManager.connectTo(server, {
      as: signer,
    });
    const offRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: offManager,
      experimental: { serverExecution: false },
    });
    try {
      expect(() => offRuntime.installSealDestination(newWave())).toThrow(
        "EXPERIMENTAL_SERVER_EXECUTION",
      );
    } finally {
      await offRuntime.dispose();
      await offManager.close();
    }
  });

  it("refuses an unstamped seal: every server-side commit path stamps its run context (RULED 2026-08-05)", async () => {
    const wave = newWave();
    runtime.installSealDestination(wave);
    const doc = runtime.getCell<{ value: number }>(
      space,
      "wave-unstamped",
      undefined,
    );
    const seqBefore = Engine.serverSeq(engine);

    // No stampWaveRunContext call: the seal destination must refuse
    // loudly — never fall back to an anonymous derivation. (Red-first:
    // pre-ruling, this commit was ACCEPTED as an anonymous
    // contribution — error undefined, contributionCount 1.)
    const tx = runtime.edit();
    doc.withTx(tx).set({ value: 1 });
    await expect(tx.commit().settled).rejects.toThrow(
      "unstamped transaction sealed into a wave",
    );

    // Nothing entered the wave and nothing reached the store.
    expect(wave.contributionCount).toBe(0);
    expect(Engine.serverSeq(engine)).toBe(seqBefore);
    runtime.clearSealDestination();
  });

  it("attributes a proven-no-commit row-label refusal to the failed operation's one served event", async () => {
    const wave = newWave();
    runtime.installSealDestination(wave);
    const first = runtime.getCell<{ value: number }>(
      space,
      "row-label-owner-first",
      undefined,
    );
    const second = runtime.getCell<{ value: number }>(
      space,
      "row-label-owner-second",
      undefined,
    );
    for (
      const [cell, eventId, index, seq] of [
        [first, "row-label-event-first", 2, 12],
        [second, "row-label-event-second", 5, 15],
      ] as const
    ) {
      const tx = runtime.edit();
      stampWaveRunContext(tx, {
        actionId: `row-label-owner:${eventId}`,
        kind: "event-handler",
        eventId,
        streamEntry: {
          sidecarId: "of:stream-events:row-label-owner",
          index,
          seq,
        },
      });
      cell.withTx(tx).set({ value: seq });
      expect((await tx.commit().settled).error).toBeUndefined();
    }
    runtime.clearSealDestination();

    const inner = newSink();
    const sink: WaveCommitSink = {
      currentHeads: (target, docs) => inner.currentHeads(target, docs),
      concurrentWritePaths: (target, doc, sinceSeq) =>
        inner.concurrentWritePaths(target, doc, sinceSeq),
      commitWave: (batch) => {
        const failedOperation = batch.operations.findIndex((operation) =>
          operation.op !== "sqlite" &&
          operation.id === second.getAsNormalizedFullLink().id
        );
        expect(failedOperation).toBeGreaterThanOrEqual(0);
        return Promise.resolve({
          error: {
            name: "RowLabelCommitError",
            message: "sqlite commit refused: synthetic owner pin",
            failedOperation,
          },
        });
      },
    };
    const outcome = await wave.commitWave(sink);
    await wave.settled();

    expect(outcome.requeuedEventIds).toEqual([
      "row-label-event-first",
      "row-label-event-second",
    ]);
    expect(outcome.provenNoCommitDeliveryFailures).toEqual([{
      eventId: "row-label-event-second",
      streamEntry: {
        sidecarId: "of:stream-events:row-label-owner",
        index: 5,
        seq: 15,
      },
      failureClass: "protocol",
      recoveryEpoch: "row-label-verdict",
      permanentEvidence: true,
    }]);
  });

  it("preserves a row-label refusal's failed operation at the engine sink boundary", () => {
    const error = new Engine.RowLabelCommitError(
      "sqlite commit refused: synthetic operation pin",
    );
    error.operationIndex = 4;
    expect(waveCommitFailureResult(error)).toEqual({
      error: {
        name: "RowLabelCommitError",
        message: "sqlite commit refused: synthetic operation pin",
        failedOperation: 4,
      },
    });
    expect(waveCommitFailureResult("plain refusal")).toEqual({
      error: {
        name: "WaveCommitRejected",
        message: "plain refusal",
      },
    });
  });

  describe("the space's access-list document", () => {
    // The seal refuses a run that writes the document, and the engine and
    // the sink refuse a batch that carries such a write. The cases below
    // past the first build their batches directly, so that nothing but the
    // backstop stands between the write and the store.

    /** A set of the whole access-list document of `target`. */
    const aclSet = (target: MemorySpace, owner: string) =>
      ({
        op: "set",
        id: `of:${target}`,
        value: { value: { [owner]: "OWNER" } },
      }) as const;

    it("refuses at the seal a run writing the document, and nothing enters the wave", async () => {
      // The seal's own result is what the case reads, and the wave is
      // abandoned before any assertion: a transaction the seal accepted
      // would otherwise wait for a wave commit that never comes.

      const wave = newWave();
      const sealed = Promise.withResolvers<
        Awaited<ReturnType<WaveAccumulator["seal"]>>
      >();
      runtime.installSealDestination({
        seal: async (tx) => {
          const result = await wave.seal(tx);
          sealed.resolve(result);
          return result;
        },
      });
      seedGenesisAcl(engine, space);
      const tx = runtime.edit();
      stampWaveRunContext(tx, {
        actionId: "acl-document-seal",
        kind: "event-handler",
        eventId: "e-acl-document-seal",
      });
      tx.writeOrThrow(
        { space, id: `of:${space}`, type: "application/json", path: [] },
        { value: { "did:key:mallory": "OWNER" } },
      );
      const committed = tx.commit().settled;
      const result = await sealed.promise;
      runtime.clearSealDestination();
      const contributionCount = wave.contributionCount;
      wave.abandon("test-only");

      expect(isAclDocumentWriteRefusal(result.error)).toBe(true);
      expect(result.error?.message).toContain(
        `of:${space} is the space ACL document`,
      );
      expect((await committed).error?.message).toBe(result.error?.message);
      expect(contributionCount).toBe(0);
      expect(Engine.read(engine, { id: `of:${space}` })?.value).toEqual({
        "did:key:alice": "OWNER",
      });
    });

    it("refuses a home batch writing the document at the engine, naming the operation", async () => {
      const lease = await liveLease();
      seedGenesisAcl(engine, space);
      const seqBefore = Engine.serverSeq(engine);
      const refused = await newSink().commitWave({
        space,
        home: true,
        basisSeq: seqBefore,
        rebasedHeads: [],
        operations: [
          { op: "set", id: "of:acl-document-home-data", value: { value: 1 } },
          aclSet(space, "did:key:mallory"),
        ],
        preconditions: [],
        annotations: [],
        consequenceOf: [],
        basisInstances: [],
        holder: lease.holder,
      });

      expect(refused.error).toEqual({
        name: "AclDocumentWriteRefused",
        message: expect.stringContaining(`writes of:${space}`),
        failedOperation: 1,
      });
      expect(Engine.serverSeq(engine)).toBe(seqBefore);
      expect(Engine.read(engine, { id: `of:${space}` })?.value).toEqual({
        "did:key:alice": "OWNER",
      });
    });

    it("refuses a foreign batch writing the target's document, naming the operation", async () => {
      const foreignSigner = await Identity.fromPassphrase(
        "wave sink acl document foreign space",
      );
      const foreign = foreignSigner.did() as MemorySpace;
      const foreignEngine = await server.engineForSpace(foreign);
      seedGenesisAcl(foreignEngine, foreign);
      const sink = new EngineWaveCommitSink({
        engineFor: () => foreignEngine,
        sessionId: executionLeaseHolder(`service:${space}`),
      });
      const refused = await sink.commitWave({
        space: foreign,
        home: false,
        basisSeq: 0,
        rebasedHeads: [],
        operations: [aclSet(foreign, "did:key:mallory")],
        preconditions: [],
        annotations: [],
        consequenceOf: [],
        basisInstances: [],
        holder: undefined,
        delegated: {
          actingPrincipal: "did:key:alice",
          capabilityRef: "event-consequence:e-acl-document-foreign",
        },
      });

      expect(refused.error).toEqual({
        name: "AclDocumentWriteRefused",
        message: expect.stringContaining(`writes of:${foreign}`),
        failedOperation: 0,
      });
      expect(Engine.serverSeq(foreignEngine)).toBe(1);
      expect(Engine.read(foreignEngine, { id: `of:${foreign}` })?.value)
        .toEqual({ "did:key:alice": "OWNER" });
    });

    describe("a seal refusal's effect on its event", () => {
      // Each case seals a data write and then a write to the document for
      // one event, noting the refused seal the way the serving loop's seal
      // wrapper does, and commits the wave.

      /**
       * Seals both writes for event `eventId`, with `streamEntry` on both
       * run contexts when it is given, and commits the wave.
       */
      const commitDataAndRefusedWrite = async (
        eventId: string,
        streamEntry?: { sidecarId: string; index: number; seq: number },
      ) => {
        const lease = await liveLease();
        const wave = newWave({ lease });
        runtime.installSealDestination({
          seal: async (tx) => {
            const result = await wave.seal(tx);
            if (result.error !== undefined) {
              wave.noteSealFailure(waveRunContextOf(tx), result.error);
            }
            return result;
          },
        });
        const stamp = (tx: IExtendedStorageTransaction, actionId: string) =>
          stampWaveRunContext(tx, {
            actionId,
            kind: "event-handler",
            eventId,
            ...(streamEntry === undefined ? {} : { streamEntry }),
          });
        const data = runtime.getCell<{ value: number }>(
          space,
          `acl-document-requeue-data:${eventId}`,
          undefined,
        );
        const dataTx = runtime.edit();
        stamp(dataTx, `acl-document-requeue-data:${eventId}`);
        data.withTx(dataTx).set({ value: 1 });
        expect((await dataTx.commit().settled).error).toBeUndefined();
        const aclTx = runtime.edit();
        stamp(aclTx, `acl-document-requeue-acl:${eventId}`);
        aclTx.writeOrThrow(
          { space, id: `of:${space}`, type: "application/json", path: [] },
          { value: { "did:key:mallory": "OWNER" } },
        );
        const aclCommitted = await aclTx.commit().settled;
        runtime.clearSealDestination();
        const outcome = await wave.commitWave(newSink());
        await wave.settled();
        return {
          outcome,
          aclCommitted,
          dataId: data.getAsNormalizedFullLink().id,
        };
      };

      it("requeues an in-process run's event, withdrawing its other writes", async () => {
        const { outcome, aclCommitted, dataId } =
          await commitDataAndRefusedWrite("acl-document-in-process");

        expect(isAclDocumentWriteRefusal(aclCommitted.error)).toBe(true);
        expect(outcome.requeuedEventIds).toEqual(["acl-document-in-process"]);
        expect(outcome.committedEventIds).toEqual([]);
        expect(Engine.selectDocHead(engine, { id: dataId, scopeKey: "space" }))
          .toBe(0);
      });

      it("commits a durable entry's other writes, requeueing nothing", async () => {
        const { outcome, aclCommitted, dataId } =
          await commitDataAndRefusedWrite("acl-document-durable", {
            sidecarId: "of:stream-events:acl-document-durable",
            index: 0,
            seq: 1,
          });

        expect(isAclDocumentWriteRefusal(aclCommitted.error)).toBe(true);
        expect(outcome.requeuedEventIds).toEqual([]);
        expect(outcome.committedEventIds).toEqual(["acl-document-durable"]);
        expect(Engine.selectDocHead(engine, { id: dataId, scopeKey: "space" }))
          .toBeGreaterThan(0);
      });
    });

    it("attributes a home batch's refusal to the failed operation's one served event", async () => {
      const wave = newWave();
      runtime.installSealDestination(wave);
      const first = runtime.getCell<{ value: number }>(
        space,
        "acl-document-owner-first",
        undefined,
      );
      const second = runtime.getCell<{ value: number }>(
        space,
        "acl-document-owner-second",
        undefined,
      );
      for (
        const [cell, eventId, index, seq] of [
          [first, "acl-document-event-first", 2, 12],
          [second, "acl-document-event-second", 5, 15],
        ] as const
      ) {
        const tx = runtime.edit();
        stampWaveRunContext(tx, {
          actionId: `acl-document-owner:${eventId}`,
          kind: "event-handler",
          eventId,
          streamEntry: {
            sidecarId: "of:stream-events:acl-document-owner",
            index,
            seq,
          },
        });
        cell.withTx(tx).set({ value: seq });
        expect((await tx.commit().settled).error).toBeUndefined();
      }
      runtime.clearSealDestination();

      const inner = newSink();
      const sink: WaveCommitSink = {
        currentHeads: (target, docs) => inner.currentHeads(target, docs),
        concurrentWritePaths: (target, doc, sinceSeq) =>
          inner.concurrentWritePaths(target, doc, sinceSeq),
        commitWave: (batch) =>
          Promise.resolve({
            error: {
              name: "AclDocumentWriteRefused",
              message: "synthetic access-list refusal",
              failedOperation: batch.operations.findIndex((operation) =>
                operation.op !== "sqlite" &&
                operation.id === second.getAsNormalizedFullLink().id
              ),
            },
          }),
      };
      const outcome = await wave.commitWave(sink);
      await wave.settled();

      expect(outcome.aborted).toBe("rejected");
      expect(outcome.provenNoCommitDeliveryFailures).toEqual([{
        eventId: "acl-document-event-second",
        streamEntry: {
          sidecarId: "of:stream-events:acl-document-owner",
          index: 5,
          seq: 15,
        },
        failureClass: "protocol",
        recoveryEpoch: "acl-document-write",
        permanentEvidence: true,
      }]);
    });
  });

  describe("a served run's access-list changes", () => {
    // These drive the wave's own handling of a staged change, with the
    // memory server's decisions stood in for: the seal's check by
    // `spaceAccessAuthority`, and the commit by the sink's hook.

    const alice = "did:key:z6Mk-wave-access-alice";

    /**
     * Stamps `tx` as a run delivering the durable entry of `eventId` for
     * alice, and stages a grant to carol in `space` on it.
     */
    const stageGrant = (tx: IExtendedStorageTransaction, eventId: string) => {
      stampWaveRunContext(tx, {
        actionId: `access-change/${eventId}`,
        kind: "event-handler",
        eventId,
        streamEntry: {
          sidecarId: "of:stream-events:wave-access",
          index: 0,
          seq: 1,
        },
        acting: { user: alice, session: "wave-access-session" },
        capabilityRef: `event-consequence:${eventId}`,
      });
      stageSpaceAccessChanges(
        tx,
        new Map([[space, [{
          principal: "did:key:z6Mk-wave-access-carol",
          level: "READ" as const,
          actor: alice,
        }]]]),
      );
    };

    /** A sink whose access-list hook records each change and returns `verdict`. */
    const accessSink = (
      holder: string,
      verdict:
        | { refused: string; deleted?: true }
        | { admitted: true; seq?: number },
      committed: string[],
    ) =>
      new EngineWaveCommitSink({
        engineFor: () => engine,
        sessionId: holder,
        commitServedAclChange: (change) => {
          committed.push(change.capabilityRef);
          return Promise.resolve(verdict);
        },
      });

    it("holds a change-only contribution's settlement until the wave commits the change", async () => {
      const lease = await liveLease();
      const wave = newWave({
        lease,
        spaceAccessAuthority: () => Promise.resolve({ admitted: true }),
      });
      runtime.installSealDestination(wave);
      const tx = runtime.edit();
      stageGrant(tx, "e-change-only");
      expect((await tx.commit().settled).error).toBeUndefined();
      // Another run's write gives the wave's home batch an operation, which
      // a batch carrying a consequence needs.
      const other = runtime.edit();
      stampWaveRunContext(other, {
        actionId: "access-change/other",
        kind: "bookkeeping",
      });
      runtime.getCell<{ n: number }>(space, "wave-access-other", undefined)
        .withTx(other).set({ n: 1 });
      expect((await other.commit().settled).error).toBeUndefined();
      runtime.clearSealDestination();
      const settlement = waveSettlementOf(tx)!;
      let settledBeforeCommit = false;
      settlement.then(() => {
        settledBeforeCommit = true;
      });
      // A settlement that needed no wave would have resolved by the end of
      // this turn.
      await flushMicrotasks();
      expect(settledBeforeCommit).toBe(false);
      const committed: string[] = [];

      const outcome = await wave.commitWave(
        accessSink(lease.holder, { admitted: true, seq: 7 }, committed),
      );

      expect(committed).toEqual(["event-consequence:e-change-only"]);
      expect(outcome.dispositions).toEqual([
        { kind: "committed" },
        { kind: "committed" },
      ]);
      expect((await settlement).error).toBeUndefined();
    });

    it("requeues the event of a change the commit refuses, and commits none of the run's writes", async () => {
      const lease = await liveLease();
      const wave = newWave({
        lease,
        spaceAccessAuthority: () => Promise.resolve({ admitted: true }),
      });
      runtime.installSealDestination(wave);
      const doc = runtime.getCell<{ n: number }>(
        space,
        "wave-access-refused",
        undefined,
      );
      const tx = runtime.edit();
      stageGrant(tx, "e-refused");
      doc.withTx(tx).set({ n: 1 });
      expect((await tx.commit().settled).error).toBeUndefined();
      runtime.clearSealDestination();
      const committed: string[] = [];

      const outcome = await wave.commitWave(
        accessSink(
          lease.holder,
          { refused: "the list changed since the seal" },
          committed,
        ),
      );
      await wave.settled();

      expect(committed).toEqual(["event-consequence:e-refused"]);
      expect(outcome.dispositions).toEqual([{ kind: "requeued" }]);
      expect(outcome.requeuedEventIds).toEqual(["e-refused"]);
      expect(
        Engine.read(engine, { id: doc.getAsNormalizedFullLink().id }),
      ).toBeNull();
    });

    it("aborts the wave as `space-deleted` when the commit refuses a change to its own space's list for the deletion", async () => {
      const lease = await liveLease();
      const wave = newWave({
        lease,
        spaceAccessAuthority: () => Promise.resolve({ admitted: true }),
      });
      runtime.installSealDestination(wave);
      const doc = runtime.getCell<{ n: number }>(
        space,
        "wave-access-deleted",
        undefined,
      );
      const tx = runtime.edit();
      stageGrant(tx, "e-deleted");
      doc.withTx(tx).set({ n: 1 });
      expect((await tx.commit().settled).error).toBeUndefined();
      runtime.clearSealDestination();
      const committed: string[] = [];

      const outcome = await wave.commitWave(
        accessSink(
          lease.holder,
          { refused: `Space ${space} is deleted`, deleted: true },
          committed,
        ),
      );
      await wave.settled();

      expect(outcome.aborted).toBe("space-deleted");
      expect(outcome.dispositions).toEqual([{ kind: "requeued" }]);
      expect(
        Engine.read(engine, { id: doc.getAsNormalizedFullLink().id }),
      ).toBeNull();
    });

    it("refuses at the seal a change whose run is not delivering a durable entry", async () => {
      const wave = newWave({
        spaceAccessAuthority: () => Promise.resolve({ admitted: true }),
      });
      runtime.installSealDestination(wave);
      const tx = runtime.edit();
      stampWaveRunContext(tx, {
        actionId: "access-change/in-process",
        kind: "event-handler",
        eventId: "e-in-process",
        acting: { user: alice },
        capabilityRef: "event-consequence:e-in-process",
      });
      stageSpaceAccessChanges(
        tx,
        new Map([[space, [{
          principal: "did:key:z6Mk-wave-access-carol",
          level: "READ" as const,
          actor: alice,
        }]]]),
      );

      const result = await tx.commit().settled;
      runtime.clearSealDestination();
      const contributionCount = wave.contributionCount;
      wave.abandon("test-only");

      expect(isAclDocumentWriteRefusal(result.error)).toBe(true);
      expect(result.error?.message).toContain(
        "Only a handler run delivering a durable stream entry",
      );
      expect(contributionCount).toBe(0);
    });
  });

  it("keeps a durable wave successful when its admission readback fails", async () => {
    const lease = await liveLease();
    const wave = newWave({ lease });
    runtime.installSealDestination(wave);
    const cell = runtime.getCell<{ value: number }>(
      space,
      "report-failure",
      undefined,
    );
    const tx = runtime.edit();
    stampWaveRunContext(tx, { actionId: "report-failure", kind: "derivation" });
    cell.withTx(tx).set({ value: 42 });
    expect((await tx.commit().settled).error).toBeUndefined();
    runtime.clearSealDestination();
    const sink = new EngineWaveCommitSink({
      engineFor: () => engine,
      sessionId: executionLeaseHolder(`service:${space}`),
      reportCommit: () => {
        throw new Error("unexpected report after readback failure");
      },
    });
    const prepare = engine.prepare;
    let failures = 0;
    let outcome;
    {
      using _prepare = stub(engine, "prepare", (sql: string) => {
        if (sql.includes("SELECT seq, branch, class, holder, session_id")) {
          failures++;
          throw new Error("readback failed after commit");
        }
        return prepare(sql);
      });
      outcome = await wave.commitWave(sink);
    }
    await wave.settled();
    expect(failures).toBe(1);
    expect(outcome.aborted).toBeUndefined();
    expect(outcome.dispositions).toEqual([{ kind: "committed" }]);
    expect(
      Engine.read(engine, { id: cell.getAsNormalizedFullLink().id })?.value,
    ).toEqual({ value: 42 });
  });

  it("seals into the wave instead of committing; later txs read the layered view; the wave commits once", async () => {
    const lease = await liveLease();
    const leasedWave = newWave({ lease });
    runtime.installSealDestination(leasedWave);

    const a = runtime.getCell<{ value: number }>(space, "wave-a", undefined);
    const b = runtime.getCell<{ value: number }>(space, "wave-b", undefined);
    const seqBefore = Engine.serverSeq(engine);

    const tx1 = runtime.edit();
    stampWaveRunContext(tx1, { actionId: "derive-a", kind: "derivation" });
    a.withTx(tx1).set({ value: 1 });
    expect((await tx1.commit().settled).error).toBeUndefined();

    // Nothing reached the store: the sealed write lives in the overlay.
    expect(Engine.serverSeq(engine)).toBe(seqBefore);

    // The layered view: a later action tx reads the sealed write through
    // the ordinary read path, and its own write joins the wave.
    const tx2 = runtime.edit();
    stampWaveRunContext(tx2, { actionId: "derive-b", kind: "derivation" });
    const seen = a.withTx(tx2).get();
    expect(seen).toEqual({ value: 1 });
    b.withTx(tx2).set({ value: seen!.value + 1 });
    expect((await tx2.commit().settled).error).toBeUndefined();
    expect(leasedWave.contributionCount).toBe(2);

    runtime.clearSealDestination();
    const outcome = await leasedWave.commitWave(newSink());
    await leasedWave.settled();

    expect(outcome.aborted).toBeUndefined();
    expect(outcome.supersededWrites).toBe(0);
    expect(outcome.dispositions).toEqual([
      { kind: "committed" },
      { kind: "committed" },
    ]);
    // ONE derived commit carries both actions' writes, in seal order.
    expect(Engine.serverSeq(engine)).toBe(outcome.seq);
    const aLink = a.getAsNormalizedFullLink();
    const bLink = b.getAsNormalizedFullLink();
    const revisions = engine.database.prepare(
      `SELECT id FROM revision WHERE seq = :seq ORDER BY op_index`,
    ).all({ seq: outcome.seq }) as { id: string }[];
    expect(revisions.map((r) => r.id)).toEqual([aLink.id, bLink.id]);
    const commitMeta = engine.database.prepare(
      `SELECT class, holder FROM "commit" WHERE seq = :seq`,
    ).get({ seq: outcome.seq }) as { class: string; holder: string };
    expect(commitMeta.class).toBe("derived");
    expect(commitMeta.holder).toBe(lease.holder);
  });

  it("annotates each space-scoped write of a run that acts as nobody with the action whose run made it", async () => {
    const lease = await liveLease();
    const leasedWave = newWave({ lease });
    runtime.installSealDestination(leasedWave);
    const a = runtime.getCell<{ value: number }>(space, "made-a", undefined);
    const b = runtime.getCell<{ value: number }>(space, "made-b", undefined);
    const tx1 = runtime.edit();
    stampWaveRunContext(tx1, { actionId: "derive-a", kind: "derivation" });
    a.withTx(tx1).set({ value: 1 });
    expect((await tx1.commit().settled).error).toBeUndefined();
    const tx2 = runtime.edit();
    stampWaveRunContext(tx2, { actionId: "derive-b", kind: "derivation" });
    b.withTx(tx2).set({ value: 2 });
    expect((await tx2.commit().settled).error).toBeUndefined();
    runtime.clearSealDestination();

    const outcome = await leasedWave.commitWave(newSink());
    await leasedWave.settled();

    const row = engine.database.prepare(
      `SELECT annotations FROM "commit" WHERE seq = :seq`,
    ).get({ seq: outcome.seq }) as { annotations: string };
    expect(decodeMemoryBoundary(row.annotations)).toEqual([
      { op: 0, action: "derive-a" },
      { op: 1, action: "derive-b" },
    ]);
  });

  it("drops superseded pure writes (C8a) and the derivations that read them; the authored value survives", async () => {
    const lease = await liveLease();
    const wave = newWave({ lease });
    runtime.installSealDestination(wave);

    const x = runtime.getCell<{ value: number }>(space, "wave-x", undefined);
    const z = runtime.getCell<{ value: number }>(space, "wave-z", undefined);

    const tx1 = runtime.edit();
    stampWaveRunContext(tx1, { actionId: "derive-x", kind: "derivation" });
    x.withTx(tx1).set({ value: 10 });
    expect((await tx1.commit().settled).error).toBeUndefined();
    const tx1Settlement = waveSettlementOf(tx1);
    expect(tx1Settlement).toBeDefined();

    const tx2 = runtime.edit();
    stampWaveRunContext(tx2, { actionId: "derive-z", kind: "derivation" });
    const seen = x.withTx(tx2).get();
    z.withTx(tx2).set({ value: seen!.value + 1 });
    expect((await tx2.commit().settled).error).toBeUndefined();

    // A concurrent authored commit lands mid-wave and moves x's head past
    // the wave's basis: the next wave's input, and this wave's conflict.
    const xLink = x.getAsNormalizedFullLink();
    Engine.applyCommit(engine, {
      sessionId: "rival-session",
      principal: "user:rival",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: xLink.id,
          value: { value: { value: 99 } },
        }],
      },
    });

    runtime.clearSealDestination();
    const outcome = await wave.commitWave(newSink());
    await wave.settled();
    const tx1Settled = await tx1Settlement!;

    // The superseded pure write dropped (counted), and the derivation
    // that READ the withdrawn write dropped with it — nothing derived
    // from withdrawn state commits.
    expect(outcome.aborted).toBeUndefined();
    expect(outcome.supersededWrites).toBe(1);
    expect(outcome.dependencyDroppedWrites).toBe(1);
    expect(outcome.dispositions[0]).toEqual({ kind: "dropped" });
    expect(outcome.dispositions[1]).toEqual({ kind: "dropped" });
    expect(
      (tx1Settled.error as { waveWithdrawalCause?: unknown } | undefined)
        ?.waveWithdrawalCause,
    ).toBe("contribution-dropped");
    // No wave commit happened at all (nothing survived), and the
    // authored value stands — dropping is what makes that sound.
    expect(outcome.seq).toBeUndefined();
    const zLink = z.getAsNormalizedFullLink();
    expect(
      Engine.selectDocHead(engine, { id: zLink.id, scopeKey: "space" }),
    ).toBe(0);
    const stored = Engine.readState(engine, { id: xLink.id });
    expect(stored?.document).toEqual({ value: { value: 99 } });
  });

  it("warns for each dropped reader with the chain of withdrawn writes it read, back to the superseded write", async () => {
    const lease = await liveLease();
    const wave = newWave({ lease });
    runtime.installSealDestination(wave);

    const x = runtime.getCell<{ value: number }>(space, "chain-x", undefined);
    const z = runtime.getCell<{ value: number }>(space, "chain-z", undefined);
    const w = runtime.getCell<{ value: number }>(space, "chain-w", undefined);

    const tx1 = runtime.edit();
    stampWaveRunContext(tx1, { actionId: "derive-x", kind: "derivation" });
    x.withTx(tx1).set({ value: 10 });
    expect((await tx1.commit().settled).error).toBeUndefined();

    const tx2 = runtime.edit();
    stampWaveRunContext(tx2, { actionId: "derive-z", kind: "derivation" });
    z.withTx(tx2).set({ value: x.withTx(tx2).get()!.value + 1 });
    expect((await tx2.commit().settled).error).toBeUndefined();

    const tx3 = runtime.edit();
    stampWaveRunContext(tx3, { actionId: "derive-w", kind: "derivation" });
    w.withTx(tx3).set({ value: z.withTx(tx3).get()!.value + 1 });
    expect((await tx3.commit().settled).error).toBeUndefined();

    const xId = x.getAsNormalizedFullLink().id;
    const zId = z.getAsNormalizedFullLink().id;
    Engine.applyCommit(engine, {
      sessionId: "rival-session",
      principal: "user:rival",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{ op: "set", id: xId, value: { value: { value: 99 } } }],
      },
    });

    runtime.clearSealDestination();
    const warnings: string[] = [];
    const warn = stub(console, "warn", (...args: unknown[]) => {
      warnings.push(args.map(String).join(" "));
    });
    try {
      await wave.commitWave(newSink());
      await wave.settled();
    } finally {
      warn.restore();
    }

    const superseded = `written by action=derive-x kind=derivation ` +
      `eventId=<none>, which had that write superseded by a concurrent ` +
      `commit.`;
    const dropped = warnings.filter((line) =>
      line.includes("contribution-dropped")
    );
    expect(dropped).toHaveLength(2);
    expect(dropped[0]).toContain(
      `action=derive-z kind=derivation eventId=<none>: pure derivation ` +
        `dropped`,
    );
    expect(dropped[0]).toContain(`It read \`${xId} space\`, ${superseded}`);
    expect(dropped[1]).toContain(
      `action=derive-w kind=derivation eventId=<none>: pure derivation ` +
        `dropped`,
    );
    expect(dropped[1]).toContain(
      `It read \`${zId} space\`, written by action=derive-z ` +
        `kind=derivation eventId=<none>, which was dropped. ` +
        `That run read \`${xId} space\`, ${superseded}`,
    );
  });

  it("warns for a reader of a requeued event's write with that event's id", async () => {
    const lease = await liveLease();
    const wave = newWave({ lease });
    runtime.installSealDestination(wave);

    const y = runtime.getCell<{ value: number }>(space, "chain-y", undefined);
    const q = runtime.getCell<{ value: number }>(space, "chain-q", undefined);

    const handlerTx = runtime.edit();
    stampWaveRunContext(handlerTx, {
      actionId: "handle-vote",
      kind: "event-handler",
      eventId: "e1",
      acting: { user: "did:key:alice", session: "sess-1" },
    });
    y.withTx(handlerTx).set({ value: 1 });
    expect((await handlerTx.commit().settled).error).toBeUndefined();

    const readerTx = runtime.edit();
    stampWaveRunContext(readerTx, { actionId: "derive-q", kind: "derivation" });
    q.withTx(readerTx).set({ value: y.withTx(readerTx).get()!.value + 1 });
    expect((await readerTx.commit().settled).error).toBeUndefined();

    // A whole-doc set never commutes with the handler's, so the handler's
    // consequence requeues rather than rebasing.
    const yId = y.getAsNormalizedFullLink().id;
    Engine.applyCommit(engine, {
      sessionId: "rival-session",
      principal: "user:rival",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{ op: "set", id: yId, value: { value: { value: 9 } } }],
      },
    });

    runtime.clearSealDestination();
    const warnings: string[] = [];
    const warn = stub(console, "warn", (...args: unknown[]) => {
      warnings.push(args.map(String).join(" "));
    });
    let outcome: WaveCommitOutcome;
    try {
      outcome = await wave.commitWave(newSink());
      await wave.settled();
    } finally {
      warn.restore();
    }

    expect(outcome.requeuedEventIds).toEqual(["e1"]);
    const dropped = warnings.filter((line) =>
      line.includes("contribution-dropped")
    );
    expect(dropped).toHaveLength(1);
    expect(dropped[0]).toContain(
      `action=derive-q kind=derivation eventId=<none>: pure derivation ` +
        `dropped`,
    );
    expect(dropped[0]).toContain(
      `It read \`${yId} space\`, written by action=handle-vote ` +
        `kind=event-handler eventId=e1, which was requeued.`,
    );
  });

  it("drops a derived write over an intrusion the sealing replica had not taken, though the wave's basis covers it — never a blind clobber", async () => {
    // A wave's basis is the serverSeq it OPENED at, while the view its runs
    // read is the replica's. A commit admitted before the wave opened and
    // never taken by the replica is counted in the basis and absent from
    // the view, so the doc's head sits at or below the basis while the
    // derivation that wrote it never saw the value there.

    const w = runtime.getCell<{ value: number }>(
      space,
      "wave-stale-read",
      undefined,
    );
    // The replica takes the doc while it is ABSENT: confirmed read seq 0.
    await w.sync();
    const wLink = w.getAsNormalizedFullLink();
    // The authored commit lands BEFORE the wave opens — the replica never
    // takes it, a direct engine apply reaching no session — so the doc's
    // head sits at or below the basis the wave is about to open at.
    Engine.applyCommit(engine, {
      sessionId: "rival-session",
      principal: "user:rival",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: wLink.id,
          value: { value: { value: 99 } },
        }],
      },
    });
    const lease = await liveLease();
    const wave = newWave({ lease });
    expect(
      Engine.selectDocHead(engine, { id: wLink.id, scopeKey: "space" }),
    ).toBeLessThanOrEqual(wave.basisSeq);
    runtime.installSealDestination(wave);

    const tx = runtime.edit();
    stampWaveRunContext(tx, { actionId: "derive-w", kind: "derivation" });
    expect(w.withTx(tx).get()).toBeUndefined();
    w.withTx(tx).set({ value: 1 });
    expect((await tx.commit().settled).error).toBeUndefined();
    const settlement = waveSettlementOf(tx);
    expect(settlement).toBeDefined();

    runtime.clearSealDestination();
    const outcome = await wave.commitWave(newSink());
    await wave.settled();

    expect(outcome.aborted).toBeUndefined();
    expect(outcome.supersededWrites).toBe(1);
    expect(outcome.dispositions[0]).toEqual({ kind: "dropped" });
    expect(
      ((await settlement!).error as
        | { waveWithdrawalCause?: unknown }
        | undefined)?.waveWithdrawalCause,
    ).toBe("contribution-dropped");
    // The authored value stands: nothing of the wave reached the store.
    expect(outcome.seq).toBeUndefined();
    expect(Engine.readState(engine, { id: wLink.id })?.document).toEqual({
      value: { value: 99 },
    });
  });

  it("runs a seed the wave dropped again for the one draft the viewer reached, keeping the viewer's first write and leaving the draft it has not reached absent", async () => {
    // The arrival seed seeds only the drafts a viewer's demand reaches. Its
    // create of one races the viewer's first keystroke and is dropped, and
    // the retry that fills the default under the keystroke must keep to the
    // same drafts: a dropped seed of the draft the viewer sees must not seed
    // the one it does not.
    // The serving runtime holds the space's lease under its own principal,
    // which is what lets its session read a viewer's instance by name, as
    // the serving loop's does.
    const holder = executionLeaseHolder(signer.did());
    const lease = new ExecutionLeaseCycle({
      leases: engine.executionLeases,
      space,
      holder,
    });
    expect(await lease.acquire()).toBe(true);
    const ownSink = () =>
      new EngineWaveCommitSink({ engineFor: () => engine, sessionId: holder });
    const servingManager = EmulatedStorageManager.connectTo(server, {
      as: signer,
    });
    const servingRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: servingManager,
      servingPosture: true,
      experimental: { serverExecution: true },
    });
    const cleanups: (() => Promise<void>)[] = [];
    try {
      const compiled = await servingRuntime.patternManager.compilePattern({
        main: "/main.tsx",
        files: [{
          name: "/main.tsx",
          contents: `/// <cts-enable />
            import { pattern, Writable } from "commonfabric";
            interface Draft { title: string; members: string }
            export default pattern<Record<string, never>>(() => ({
              seen: Writable.perSession.of<Draft>({ title: "", members: "" }),
              hidden: Writable.perSession.of<Draft>({ title: "", members: "" }),
            }));`,
        }],
      }, { space });
      const piece = servingRuntime.getCell(space, "seed-retry-piece");
      await servingRuntime.runSynced(piece, compiled, {});
      await servingRuntime.idle();
      const seenId = piece.key("seen").resolveAsCell().getAsNormalizedFullLink()
        .id;
      const hiddenId = piece.key("hidden").resolveAsCell()
        .getAsNormalizedFullLink().id;
      // The viewer: a client of its own, whose page watches the piece and
      // writes its own instance of a draft. Its runtime runs none of the
      // pattern.
      const viewerManager = EmulatedStorageManager.connectTo(server, {
        as: signer,
      });
      const viewerRuntime = new Runtime({
        apiUrl: new URL(import.meta.url),
        storageManager: viewerManager,
        experimental: { serverExecution: true },
      });
      cleanups.push(async () => {
        await viewerRuntime.dispose();
        await viewerManager.close();
      });
      const viewer = viewerRuntime.scopeKeyIdentity;
      const viewerKey = resolveScopeKey("session", viewer);

      const waveAt = () =>
        new WaveAccumulator({
          space,
          basisSeq: Engine.serverSeq(engine),
          scopeKeyIdentity: {
            principal: signer.did(),
            sessionId: "seed-retry-wave",
          },
          replicaFor: (s) => servingManager.open(s).replica,
          lease,
        });
      // The serving loop stamps each run with its context; the seed's names
      // the viewer it seeds for, which keys its writes.
      const stamped = {
        runStamper: (
          tx: Parameters<typeof stampWaveRunContext>[0],
          info: {
            actionId?: string;
            kind?: "derivation" | "event-handler" | "bookkeeping";
            scopeKeyIdentity?: { principal?: string; sessionId?: string };
          },
        ) =>
          stampWaveRunContext(
            tx,
            {
              actionId: info.actionId,
              kind: info.kind,
              ...(info.scopeKeyIdentity === undefined
                ? {}
                : { scopeKeyIdentity: info.scopeKeyIdentity }),
            } as Parameters<typeof stampWaveRunContext>[1],
          ),
      };
      // The seed seals its create of the viewer's instance, found absent,
      // into the first wave. The viewer's first keystroke lands before that
      // wave commits.
      const first = waveAt();
      servingRuntime.installSealDestination(first, stamped);
      expect(
        await servingRuntime.runner.seedOwedDefaultsFor(piece, viewer, {
          reached: (link) => link.id === seenId,
        }),
      ).toBe(true);
      servingRuntime.clearSealDestination();
      const typed = viewerRuntime.edit();
      viewerRuntime.getCellFromLink({
        space,
        id: seenId as never,
        path: [],
        scope: "session",
      }).withTx(typed).setRawUntyped({ title: "B" });
      expect((await typed.commit().settled).error).toBeUndefined();
      // The keystroke reaches the serving replica, as its frame does in a
      // running server.
      await server.flushSessions([space]);
      await servingManager.open(space).pullToServerHead?.();
      const retry = waveAt();
      servingRuntime.installSealDestination(retry, stamped);
      const dropped = await first.commitWave(ownSink());
      await first.settled();
      expect(dropped.dispositions).toEqual([{ kind: "dropped" }]);

      for (let i = 0; i < 50 && retry.contributionCount === 0; i++) {
        await clock.settle();
      }
      expect(retry.contributionCount).toBe(1);
      servingRuntime.clearSealDestination();
      const landed = await retry.commitWave(ownSink());
      await retry.settled();
      expect(landed.dispositions).toEqual([{ kind: "committed" }]);

      expect(
        Engine.readState(engine, { id: seenId, scopeKey: viewerKey })
          ?.document?.value,
      ).toEqual({ title: "B", members: "" });
      expect(
        Engine.readState(engine, { id: hiddenId, scopeKey: viewerKey })
          ?.document,
      ).toBeUndefined();
    } finally {
      servingRuntime.clearSealDestination();
      for (const cleanup of cleanups) await cleanup();
      await servingRuntime.dispose();
      await servingManager.close();
    }
  });

  it("drops a scoped-default seed when the viewer wrote the instance before the wave opened and the seed had yet to see the write", async () => {
    // The loop's own writes read the same lagging view. A seed that found a
    // viewer's instance absent, sealing into a wave opened after the
    // viewer's first write was admitted, would otherwise create the
    // instance over that write.

    const w = runtime.getCell<{ value: number }>(
      space,
      "wave-stale-bookkeeping",
      undefined,
    );
    await w.sync();
    const wLink = w.getAsNormalizedFullLink();
    Engine.applyCommit(engine, {
      sessionId: "rival-session",
      principal: "user:rival",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: wLink.id,
          value: { value: { value: 99 } },
        }],
      },
    });
    const lease = await liveLease();
    const wave = newWave({ lease });
    expect(
      Engine.selectDocHead(engine, { id: wLink.id, scopeKey: "space" }),
    ).toBeLessThanOrEqual(wave.basisSeq);
    runtime.installSealDestination(wave);

    const tx = runtime.edit();
    stampWaveRunContext(tx, { actionId: "seed-w", kind: "bookkeeping" });
    markScopedDefaultSeed(tx);
    expect(w.withTx(tx).get()).toBeUndefined();
    w.withTx(tx).set({ value: 1 });
    expect((await tx.commit().settled).error).toBeUndefined();
    const settlement = waveSettlementOf(tx);
    expect(settlement).toBeDefined();

    runtime.clearSealDestination();
    const outcome = await wave.commitWave(newSink());
    await wave.settled();

    expect(outcome.aborted).toBeUndefined();
    expect(outcome.dispositions[0]).toEqual({ kind: "dropped" });
    expect(
      ((await settlement!).error as
        | { waveWithdrawalCause?: unknown }
        | undefined)?.waveWithdrawalCause,
    ).toBe("contribution-dropped");
    expect(outcome.seq).toBeUndefined();
    expect(Engine.readState(engine, { id: wLink.id })?.document).toEqual({
      value: { value: 99 },
    });
  });

  it("makes a dropped bookkeeping write's retry wait until the replica has taken every commit the write lost to", async () => {
    // A dropped bookkeeping contribution, a piece start's among them, is
    // retried in place, and the retry writes every document of the dropped
    // write again over what the replica holds of it. Started before the
    // replica takes a commit the write lost to, it writes over that commit
    // without having seen it. This server sends a session the commits it
    // owes only when it is told to, so the case decides when the replica
    // takes each rival commit.

    await connectToManualServer();

    const cell = (name: string) =>
      runtime.getCell<{ value: number }>(space, name, undefined);
    const first = cell("wave-dropped-retry-first");
    const second = cell("wave-dropped-retry-second");
    const fresh = cell("wave-dropped-retry-fresh");
    await first.sync();
    await second.sync();
    const lease = await liveLease();
    const wave = newWave({ lease });
    runtime.installSealDestination(wave);

    const tx = runtime.edit();
    stampWaveRunContext(tx, { actionId: "start", kind: "bookkeeping" });
    first.withTx(tx).set({ value: 1 });
    second.withTx(tx).set({ value: 2 });
    fresh.withTx(tx).set({ value: 3 });
    expect((await tx.commit().settled).error).toBeUndefined();
    const settlement = waveSettlementOf(tx);
    expect(settlement).toBeDefined();

    // Rival sessions write the first two documents mid-wave. The replica
    // takes the write to the first before the wave commits, and the write to
    // the second only when the server is told to send it.
    const rivalSet = async (target: typeof first, value: number) => {
      const rivalStorage = EmulatedStorageManager.connectTo(server, {
        as: signer,
      });
      const rival = new Runtime({
        apiUrl: new URL(import.meta.url),
        storageManager: rivalStorage,
      });
      try {
        const rivalTx = rival.edit();
        rival.getCellFromLink<{ value: number }>(
          target.getAsNormalizedFullLink(),
        ).withTx(rivalTx).set({ value });
        expect((await rivalTx.commit().settled).error).toBeUndefined();
      } finally {
        await rival.dispose();
        await rivalStorage.close();
      }
    };
    await rivalSet(first, 99);
    await server.flushSessions([space]);
    await storageManager.open(space).pullToServerHead?.();
    await rivalSet(second, 88);

    runtime.clearSealDestination();
    const outcome = await wave.commitWave(newSink());
    await wave.settled();
    expect(outcome.dispositions[0]).toEqual({ kind: "dropped" });
    const { error } = await settlement!;
    expect(error?.waveWithdrawalCause).toBe("contribution-dropped");
    expect(second.get()).toBeUndefined();

    const seenByRetry = runtime.awaitCommitRetryReadiness(
      error,
      undefined,
      error?.supersededOutputs,
    ).then(() => ({
      first: first.get(),
      second: second.get(),
      fresh: fresh.get(),
    }));
    // A round trip to the server, over which a wait for nothing would end.
    await storageManager.open(space).pullToServerHead?.();
    await server.flushSessions([space]);
    expect(await seenByRetry).toEqual({
      first: { value: 99 },
      second: { value: 88 },
      fresh: undefined,
    });
  });

  it("commits a derived write over a move the sealing replica had not taken when the move was this tenure's OWN derived commit — not every older view is an intrusion", async () => {
    // The control for the drop above. A serving tenure advances its own
    // output documents under runs still in flight, so a view older than
    // the head is the ordinary case; only a writer the tenure's own
    // derived commits do not account for makes it a conflict. Moving the
    // check off that question stalls every re-derivation after a tenure
    // restarts.

    const lease = await liveLease();
    const w = runtime.getCell<{ value: number }>(
      space,
      "wave-own-move",
      undefined,
    );
    await w.sync();
    const wLink = w.getAsNormalizedFullLink();
    // This tenure's own derived commit, applied straight to the engine so
    // the replica does not take it.
    Engine.applyCommit(engine, {
      sessionId: lease.holder,
      space,
      commitClass: "derived",
      holder: lease.holder,
      commit: {
        // Out of the way of the sink's own counter, which shares this
        // session id and dedupes by (session, localSeq).
        localSeq: 900,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: wLink.id,
          value: { value: { value: 41 } },
        }],
      },
    });
    const wave = newWave({ lease });
    expect(
      Engine.selectDocHead(engine, { id: wLink.id, scopeKey: "space" }),
    ).toBeLessThanOrEqual(wave.basisSeq);
    runtime.installSealDestination(wave);

    const tx = runtime.edit();
    stampWaveRunContext(tx, { actionId: "derive-own", kind: "derivation" });
    w.withTx(tx).set({ value: 42 });
    expect((await tx.commit().settled).error).toBeUndefined();

    runtime.clearSealDestination();
    const outcome = await wave.commitWave(newSink());
    await wave.settled();

    expect(outcome.aborted).toBeUndefined();
    expect(outcome.supersededWrites).toBe(0);
    expect(outcome.dispositions[0]).toEqual({ kind: "committed" });
    expect(Engine.readState(engine, { id: wLink.id })?.document).toEqual({
      value: { value: 42 },
    });
  });

  it("exempts a contribution that read a doc at or after the loop's own direct commit from the conflict on it; one sealed before drops, and one that read the doc stale is refused at its own commit", async () => {
    // The direct commit writes x and y. A contribution sealed before it
    // wrote x. Two transactions opened afterwards write y: one read y with
    // the commit applied, the other read y before the replica took it,
    // and the replica's claim check at its commit refuses it ahead of the
    // wave — a stale read never seals.
    const lease = await liveLease();
    const wave = newWave({ lease });
    runtime.installSealDestination(wave);
    const x = runtime.getCell<{ value: number }>(
      space,
      "wave-own-x",
      undefined,
    );
    const y = runtime.getCell<{ value: number }>(
      space,
      "wave-own-y",
      undefined,
    );
    const xLink = x.getAsNormalizedFullLink();
    const yLink = y.getAsNormalizedFullLink();

    const before = runtime.edit();
    stampWaveRunContext(before, {
      actionId: "derive-x-early",
      kind: "derivation",
    });
    x.withTx(before).set({ value: 1 });
    expect((await before.commit().settled).error).toBeUndefined();

    const stale = runtime.edit();
    stampWaveRunContext(stale, {
      actionId: "derive-y-stale",
      kind: "derivation",
    });
    const staleSeen = y.withTx(stale).get()?.value ?? 0;

    Engine.applyCommit(engine, {
      sessionId: "direct-session",
      principal: signer.did(),
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [
          { op: "set", id: xLink.id, value: { value: { value: 50 } } },
          { op: "set", id: yLink.id, value: { value: { value: 50 } } },
        ],
      },
    });
    const ownSeq = Engine.serverSeq(engine);
    await y.sync();
    expect(y.get()).toEqual({ value: 50 });
    wave.noteOwnCommit(ownSeq, [
      { id: xLink.id, scopeKey: "space" },
      { id: yLink.id, scopeKey: "space" },
    ]);

    const fresh = runtime.edit();
    stampWaveRunContext(fresh, {
      actionId: "derive-y-fresh",
      kind: "derivation",
    });
    const freshSeen = y.withTx(fresh).get()?.value ?? 0;
    y.withTx(fresh).set({ value: freshSeen + 1 });
    expect((await fresh.commit().settled).error).toBeUndefined();

    y.withTx(stale).set({ value: staleSeen + 1 });
    const staleOutcome = await stale.commit({ holdSyncedUntilCovered: false })
      .verdict;
    expect(staleOutcome.error?.name).toBe("StorageTransactionInconsistent");

    runtime.clearSealDestination();
    const outcome = await wave.commitWave(newSink());
    await wave.settled();

    expect(outcome.aborted).toBeUndefined();
    expect(outcome.dispositions).toEqual([
      { kind: "dropped" },
      { kind: "committed" },
    ]);
    expect(outcome.supersededWrites).toBe(1);
    expect(Engine.readState(engine, { id: xLink.id })?.document).toEqual({
      value: { value: 50 },
    });
    expect(Engine.readState(engine, { id: yLink.id })?.document).toEqual({
      value: { value: 51 },
    });
  });

  /**
   * A wave opened before the predecessor's home commit landed, as a seal
   * opens one while that commit is in flight, so its basis predates the
   * commit. A bookkeeping run then reads `x` with the commit applied and
   * writes it, and the wave commits with the commit noted to it or not.
   */
  const predecessorCommitRace = async (
    cellName: string,
    noted: boolean,
  ): Promise<{ outcome: WaveCommitOutcome; xId: string }> => {
    const lease = await liveLease();
    const wave = newWave({ lease });
    const x = runtime.getCell<{ value: number }>(space, cellName, undefined);
    const xLink = x.getAsNormalizedFullLink();
    Engine.applyCommit(engine, {
      sessionId: "predecessor-session",
      principal: signer.did(),
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [
          { op: "set", id: xLink.id, value: { value: { value: 50 } } },
        ],
      },
    });
    const ownSeq = Engine.serverSeq(engine);
    await x.sync();
    expect(x.get()).toEqual({ value: 50 });
    if (noted) wave.noteOwnWaveCommit(ownSeq, new Set([`${xLink.id} space`]));

    runtime.installSealDestination(wave);
    const tx = runtime.edit();
    stampWaveRunContext(tx, { actionId: "seed-x", kind: "bookkeeping" });
    const seen = x.withTx(tx).get()?.value ?? 0;
    x.withTx(tx).set({ value: seen + 1 });
    expect((await tx.commit().settled).error).toBeUndefined();
    runtime.clearSealDestination();

    const outcome = await wave.commitWave(newSink());
    await wave.settled();
    return { outcome, xId: xLink.id };
  };

  it("rebases a bookkeeping write to a doc sitting at the predecessor wave's commit, landed after this wave's basis, once that commit is noted to the wave", async () => {
    const { outcome, xId } = await predecessorCommitRace(
      "wave-predecessor-noted",
      true,
    );

    expect(outcome.aborted).toBeUndefined();
    expect(outcome.dispositions).toEqual([{ kind: "committed" }]);
    expect(Engine.readState(engine, { id: xId })?.document).toEqual({
      value: { value: 51 },
    });
  });

  it("drops a bookkeeping write to a doc the predecessor wave's commit moved past this wave's basis when nothing noted that commit", async () => {
    const { outcome, xId } = await predecessorCommitRace(
      "wave-predecessor-unnoted",
      false,
    );

    expect(outcome.aborted).toBeUndefined();
    expect(outcome.dispositions).toEqual([{ kind: "dropped" }]);
    expect(Engine.readState(engine, { id: xId })?.document).toEqual({
      value: { value: 50 },
    });
  });

  it("commits a completion's memo-state writes authoritatively: a doomed sealed overlay masking the hash doc cannot elide them, so a supersede-drop never tears hash from result (completion-visibility F2)", async () => {
    // The torn-hash interleave this pins closed (the completion-visibility
    // wedge, Link 1 + Link 2):
    //
    //   1. an input-transition run's memo-state wipe rewrites the memo
    //      doc's `inputHash` and SEALS into an open wave — the replica's
    //      visible state now shows the new hash through the sealed
    //      overlay while the engine still holds the stale one;
    //   2. the effect's COMPLETION writeback commits engine-plane at
    //      `basisSeq = NOW` (racing the open wave), writing the result
    //      AND re-asserting the same `inputHash`. Diffed against the
    //      overlay, the hash write looks like a no-op — without
    //      authoritative completion writes it is ELIDED from the commit;
    //   3. the completion moved the memo doc's head past the wave's
    //      basis, so the wave commit supersede-DROPS the wipe (C8a) and
    //      the overlay rolls back.
    //
    // Durable outcome pre-fix: `result present + inputHash stale` — the
    // next run's memo guard reads "inputs changed" and destroys the
    // just-served value. The pin: after the drop, the ENGINE's hash
    // matches the served result.
    const lease = await liveLease();
    const wave = newWave({ lease });
    const sink = newSink();
    const holder = executionLeaseHolder(`service:${space}`);

    const internalDoc = runtime.getCell<{ inputHash?: string }>(
      space,
      "torn-internal",
      undefined,
    );
    const resultDoc = runtime.getCell<{ value?: string }>(
      space,
      "torn-result",
      undefined,
    );

    // Prime the STALE hash as engine + confirmed state (an ordinary
    // pushed commit — no destination installed yet).
    const primeTx = runtime.edit();
    internalDoc.withTx(primeTx).set({ inputHash: "stale" });
    expect((await primeTx.commit().settled).error).toBeUndefined();

    // The routing destination: unmarked seals ride the wave; a MARKED
    // effect-completion writeback commits as its own engine-plane commit
    // at `basisSeq = NOW` with an inline verdict — the SpaceServer
    // completion committer's core (space-server.ts §4), minus the
    // outbox/annotation carriage this pin does not need.
    const destination: TransactionSealDestination = {
      seal: async (tx) => {
        if (effectCompletionKeyOf(tx) === undefined) return wave.seal(tx);
        const inner = tx.tx;
        const sealedSpaces: Array<{
          sealed: SealedNativeCommit;
          resolveVerdict: (verdict: SealedCommitVerdict) => void;
        }> = [];
        const collector: ITransactionSealSink = {
          sealSpaceCommit: (sealSpace, native, source) => {
            const replica = storageManager.open(sealSpace).replica;
            const { promise, resolve } = Promise.withResolvers<
              SealedCommitVerdict
            >();
            sealedSpaces.push({
              sealed: replica.sealNative!(native, source, promise),
              resolveVerdict: resolve,
            });
            return Promise.resolve({ ok: {} });
          },
        };
        const result = await inner.sealInto!(collector);
        if (result.error) {
          for (const sealed of sealedSpaces) {
            sealed.resolveVerdict({
              withdrawn: { message: "completion seal failed" },
            });
          }
          return result;
        }
        const sealed = sealedSpaces[0];
        const outcome = await sink.commitWave({
          space,
          home: true,
          basisSeq: Engine.serverSeq(engine),
          rebasedHeads: [],
          operations: [...sealed.sealed.commit.operations],
          preconditions: [...sealed.sealed.commit.preconditions ?? []],
          annotations: [],
          consequenceOf: [],
          basisInstances: [],
          holder,
        });
        if (outcome.error) {
          sealed.resolveVerdict({
            withdrawn: { message: outcome.error.message },
          });
          return {
            error: {
              name: "StorageTransactionAborted",
              message: outcome.error.message,
              reason: new Error("completion-commit-rejected"),
            },
          };
        }
        sealed.resolveVerdict({ committed: { seq: outcome.ok.seq } });
        // Sequence the promotion (settleSealedCommit runs inside
        // settlement) before reporting the writeback committed.
        await sealed.sealed.settled;
        return { ok: {} };
      },
    };
    runtime.installSealDestination(destination);

    // 1. The doomed derivation: the memo-state wipe, sealed into the
    // open wave. The overlay now masks the memo doc with "new".
    const t1 = runtime.edit();
    stampWaveRunContext(t1, { actionId: "memo-wipe", kind: "derivation" });
    internalDoc.withTx(t1).key("inputHash").set("new");
    expect((await t1.commit().settled).error).toBeUndefined();

    // 2. The completion writeback, racing the open wave: the result AND
    // the hash it serves. Against the overlay the hash write is a
    // visible no-op — authoritative completion writes must carry it
    // anyway.
    const completion = await runtime.editWithRetry((tx) => {
      markEffectCompletion(tx, "fetchTest:torn-hash");
      internalDoc.withTx(tx).key("inputHash").set("new");
      resultDoc.withTx(tx).set({ value: "served" });
    });
    expect(completion.error).toBeUndefined();

    // 3. The wave commits: the completion moved the memo doc's head past
    // the wave's basis — the wipe is superseded and DROPS (C8a). The
    // drop must actually happen or this pin is vacuous.
    runtime.clearSealDestination();
    const outcome = await wave.commitWave(sink);
    await wave.settled();
    expect(outcome.aborted).toBeUndefined();
    expect(outcome.supersededWrites).toBe(1);
    expect(outcome.dispositions[0]).toEqual({ kind: "dropped" });

    // THE PIN: engine-side hash and result are CONSISTENT — the elision
    // did not tear them (pre-fix: hash "stale", result "served").
    const iLink = internalDoc.getAsNormalizedFullLink();
    expect(Engine.readState(engine, { id: iLink.id })?.document).toEqual({
      value: { inputHash: "new" },
    });
    const rLink = resultDoc.getAsNormalizedFullLink();
    expect(Engine.readState(engine, { id: rLink.id })?.document).toEqual({
      value: { value: "served" },
    });

    // And the replica's visible state agrees with the engine after the
    // drop rolled the overlay back — no stale-hash flip for later reads.
    expect(internalDoc.get()).toEqual({ inputHash: "new" });
    await lease.release();
  });

  /**
   * Seals into a first wave a handler run that writes `y` and `w`, then into
   * a second wave a run of `kind` that reads that pending `y` and writes `z`
   * (or, given `writeFree`, writes nothing and still has the wave accept
   * it), and, unless `rival` is false, has the first wave requeue its run
   * over a rival commit to `w`. `y` is in the home space, or in another
   * space, where the second run then writes nothing. Commits both waves and
   * returns the second wave's outcome and what the store holds for `z`.
   */
  const commitBehindWithdrawnWrite = async (
    kind: "event-handler" | "derivation",
    ySpace: "home" | "foreign",
    { rival = true, writeFree = false } = {},
  ) => {
    const foreign = ySpace === "home" ? space : (await Identity.fromPassphrase(
      "wave read-only space, across waves",
    )).did() as MemorySpace;
    const engines = new Map<MemorySpace, Engine.Engine>([[space, engine]]);
    if (ySpace === "foreign") {
      const foreignEngine = await server.engineForSpace(foreign);
      seedGenesisAcl(foreignEngine, foreign);
      engines.set(foreign, foreignEngine);
    }
    const sink = () =>
      new EngineWaveCommitSink({
        engineFor: (s) => engines.get(s)!,
        sessionId: executionLeaseHolder(`service:${space}`),
      });
    const lease = await liveLease();
    const y = runtime.getCell<{ value: number }>(
      foreign,
      "wave-dep-y",
      undefined,
    );
    const w = runtime.getCell<{ value: number }>(
      space,
      "wave-dep-w",
      undefined,
    );
    const z = runtime.getCell<{ value: number }>(
      space,
      "wave-dep-z",
      undefined,
    );
    const run = async (
      context: Parameters<typeof stampWaveRunContext>[1],
      body: (tx: IExtendedStorageTransaction) => void,
    ) => {
      const tx = runtime.edit();
      stampWaveRunContext(tx, context);
      body(tx);
      expect((await tx.commit().settled).error).toBeUndefined();
    };

    const wave1 = newWave({ lease });
    runtime.installSealDestination(wave1);
    await run(
      {
        actionId: "handle-b",
        kind: "event-handler",
        eventId: "b",
        acting: { user: "did:key:alice", session: "sess-1" },
        capabilityRef: "cap:test-grant",
      },
      (tx) => {
        tx.enableMultiSpaceWrites?.([foreign, space]);
        y.withTx(tx).set({ value: 1 });
        w.withTx(tx).set({ value: 1 });
      },
    );
    runtime.clearSealDestination();
    const wave2 = newWave({ lease });
    runtime.installSealDestination(wave2);
    await run(
      kind === "event-handler"
        ? { actionId: "handle-a", kind, eventId: "a" }
        : { actionId: "derive-z", kind },
      (tx) => {
        const value = y.withTx(tx).get()!.value + 1;
        if (writeFree) requireWaveAcceptance(tx);
        else z.withTx(tx).set({ value });
      },
    );
    runtime.clearSealDestination();

    // A rival commit to `w` has the first wave requeue its run.
    if (rival) {
      Engine.applyCommit(engine, {
        sessionId: "rival-session",
        principal: "user:rival",
        commit: {
          localSeq: 1,
          reads: { confirmed: [], pending: [] },
          operations: [{
            op: "set",
            id: w.getAsNormalizedFullLink().id,
            value: { value: { value: 1000 } },
          }],
        },
      });
    }
    const outcome1 = await wave1.commitWave(sink());
    await wave1.settled();
    expect(outcome1.requeuedEventIds).toEqual(rival ? ["b"] : []);

    const outcome2 = await wave2.commitWave(sink());
    await wave2.settled();
    await lease.release();
    return {
      outcome: outcome2,
      z: Engine.read(engine, { id: z.getAsNormalizedFullLink().id })?.value,
    };
  };

  for (const ySpace of ["home", "foreign"] as const) {
    const where = ySpace === "home" ? "" : ", in a space it writes nothing to,";

    it(`requeues a handler run that read${where} the pending write of an earlier wave's run that wave requeued, rather than committing it`, async () => {
      const { outcome, z } = await commitBehindWithdrawnWrite(
        "event-handler",
        ySpace,
      );
      expect(outcome.committedEventIds).toEqual([]);
      expect(outcome.requeuedEventIds).toEqual(["a"]);
      expect(z).toBeUndefined();
    });

    it(`drops a derivation that read${where} the pending write of an earlier wave's run that wave requeued, rather than committing it`, async () => {
      const { outcome, z } = await commitBehindWithdrawnWrite(
        "derivation",
        ySpace,
      );
      expect(outcome.dispositions[0]).toEqual({ kind: "dropped" });
      expect(z).toBeUndefined();
    });
  }

  it("commits a handler run that read, in a space it writes nothing to, the pending write of an earlier wave's run that wave committed", async () => {
    const { outcome, z } = await commitBehindWithdrawnWrite(
      "event-handler",
      "foreign",
      { rival: false },
    );
    expect(outcome.committedEventIds).toEqual(["a"]);
    expect(z).toEqual({ value: 2 });
  });

  it("drops a derivation that wrote nothing and read, in a space it writes nothing to, the pending write of an earlier wave's run that wave requeued", async () => {
    const { outcome } = await commitBehindWithdrawnWrite(
      "derivation",
      "foreign",
      { writeFree: true },
    );
    expect(outcome.dispositions[0]).toEqual({ kind: "dropped" });
  });

  it("commits a derivation that wrote nothing and read, in a space it writes nothing to, the pending write of an earlier wave's run that wave committed", async () => {
    const { outcome } = await commitBehindWithdrawnWrite(
      "derivation",
      "foreign",
      { rival: false, writeFree: true },
    );
    expect(outcome.dispositions[0]).toEqual({ kind: "committed" });
  });

  it("requeues a raced consequence (C8b) — never lost, never doubled across waves — and annotates + records its basis when it lands", async () => {
    const lease = await liveLease();

    const y = runtime.getCell<{ value: number }>(space, "wave-y", undefined);
    const seed = runtime.getCell<{ value: number }>(
      space,
      "wave-seed",
      undefined,
    );

    // Seed a doc the handler reads, so basis rows have a confirmed read.
    const seedTx = runtime.edit();
    seed.withTx(seedTx).set({ value: 7 });
    expect((await seedTx.commit().settled).error).toBeUndefined();
    const seedSeq = Engine.serverSeq(engine);

    const wave1 = newWave({ lease });
    runtime.installSealDestination(wave1);

    const handlerRun = async (accumulator: WaveAccumulator) => {
      const tx = runtime.edit();
      stampWaveRunContext(tx, {
        actionId: "handle-vote",
        kind: "event-handler",
        eventId: "e1",
        acting: { user: "did:key:alice", session: "sess-1" },
      });
      const base = seed.withTx(tx).get();
      y.withTx(tx).set({ value: base!.value + 1 });
      expect((await tx.commit().settled).error).toBeUndefined();
      return accumulator;
    };
    await handlerRun(wave1);

    // A rival authored write races the consequence on the same doc: a
    // whole-doc set never commutes, so the rebase conflicts semantically.
    const yLink = y.getAsNormalizedFullLink();
    Engine.applyCommit(engine, {
      sessionId: "rival-session",
      principal: "user:rival",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: yLink.id,
          value: { value: { value: 1000 } },
        }],
      },
    });

    runtime.clearSealDestination();
    const outcome1 = await wave1.commitWave(newSink());
    await wave1.settled();

    // REQUEUED, not lost, not committed, not consequenced: §3d's T3 row.
    expect(outcome1.requeuedEventIds).toEqual(["e1"]);
    expect(outcome1.committedEventIds).toEqual([]);
    expect(outcome1.dispositions[0]).toEqual({ kind: "requeued" });
    expect(outcome1.seq).toBeUndefined();

    // The later wave retries the event against fresh state: exactly once.
    // The serving loop re-drains a requeued event once its replica has taken
    // the rival's commit (§3d's catch-up gate); this fixture has no loop, so
    // it pulls the doc itself before the replay reads it.
    await takeFromStore(y);
    const wave2 = newWave({ lease });
    runtime.installSealDestination(wave2);
    await handlerRun(wave2);
    runtime.clearSealDestination();
    const sink = newSink();
    const outcome2 = await wave2.commitWave(sink);
    await wave2.settled();

    expect(outcome2.aborted).toBeUndefined();
    expect(outcome2.committedEventIds).toEqual(["e1"]);
    expect(outcome2.requeuedEventIds).toEqual([]);

    // consequenceOf carries e1 exactly once across both waves, the
    // acting identity annotations rode the write (protocol.md §1), and
    // the handler's basis rows landed per (action, instance) in the same
    // store transaction (serving-loop.md §3b).
    const rows = engine.database.prepare(
      `SELECT seq, consequence_of, annotations FROM "commit"
       WHERE consequence_of IS NOT NULL`,
    ).all() as { seq: number; consequence_of: string; annotations: string }[];
    expect(rows.length).toBe(1);
    expect(rows[0].seq).toBe(outcome2.seq);
    expect(decodeMemoryBoundary(rows[0].consequence_of)).toEqual(["e1"]);
    const annotations = decodeMemoryBoundary(rows[0].annotations) as Array<
      Record<string, unknown>
    >;
    expect(annotations).toEqual([
      {
        op: 0,
        actingUser: "did:key:alice",
        actingSession: "sess-1",
        action: "handle-vote",
      },
    ]);
    const basis = selectSchedulerBasisRows(engine, {
      branch: "",
      action: "handle-vote",
      actionScopeKey: "space",
    });
    const seedLink = seed.getAsNormalizedFullLink();
    const seedRow = basis.find((row) => row.entity === seedLink.id);
    expect(seedRow).toEqual({
      entitySpace: space,
      entity: seedLink.id,
      entityScopeKey: "space",
      seq: seedSeq,
    });
  });

  it("folds ALL of an event's contributions into its requeue — the served intent tx rolls back with its handler (Phase 4; events.md §4)", async () => {
    // Phase 4 makes an event contribute SEVERAL transactions to one
    // wave: the handler run plus the served navigateTo's intent tx
    // (builtins.md §4's split contract). Requeue must be atomic PER
    // EVENT: a requeued handler beside a SURVIVING intent would mark
    // the event consequenced (survivedEventIds) while its consequences
    // were withdrawn — lost forever behind the idempotency skip.
    // (Red-first: without the per-event fold in resolveConflicts, the
    // intent survives — dispositions [requeued, committed] — and the
    // second wave's re-run double-issues nothing only by luck.)
    const lease = await liveLease();
    const y = runtime.getCell<{ value: number }>(
      space,
      "wave-nav-y",
      undefined,
    );
    const actorKey = resolvePrincipalSessionKey("did:key:alice", "sess-1");

    const runEvent = async () => {
      // The handler run: reads + bumps y.
      const tx = runtime.edit();
      stampWaveRunContext(tx, {
        actionId: "handle-go",
        kind: "event-handler",
        eventId: "e-nav",
        acting: { user: "did:key:alice", session: "sess-1" },
      });
      const base = y.withTx(tx).get()?.value ?? 0;
      y.withTx(tx).set({ value: base + 1 });
      expect((await tx.commit().settled).error).toBeUndefined();
      // The served intent tx: SAME event, separate contribution,
      // addressed to the acting session's instance.
      const intentTx = runtime.edit();
      stampWaveRunContext(intentTx, {
        actionId: "server-execution/navigate-intent:nav-e",
        kind: "event-handler",
        eventId: "e-nav",
        acting: { user: "did:key:alice", session: "sess-1" },
        scopeKeyIdentity: {
          principal: "did:key:alice",
          sessionId: "sess-1" as never,
        },
      });
      // RAW tx write (the builtin's own shape): a Cell.set would
      // cellify the entry into a linked child doc.
      intentTx.writeValueOrThrow(
        {
          space,
          id: SERVER_EXECUTION_EFFECTS_DOC_ID,
          scope: "session",
          path: [],
        } as never,
        {
          entries: [{
            nonce: "nav:fold-test",
            kind: "navigate",
            args: { target: { id: "of:nav-target", path: [] } },
            issuedIn: null,
          }],
        } as never,
      );
      expect((await intentTx.commit().settled).error).toBeUndefined();
    };

    const wave1 = newWave({ lease });
    runtime.installSealDestination(wave1);
    await runEvent();

    // A rival authored write races ONLY the handler's consequence doc:
    // a whole-doc set never commutes, so the handler requeues — and the
    // intent (which nothing raced) must FOLD with it.
    const yLink = y.getAsNormalizedFullLink();
    Engine.applyCommit(engine, {
      sessionId: "rival-session",
      principal: "user:rival",
      commit: {
        localSeq: 51,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: yLink.id,
          value: { value: { value: 1000 } },
        }],
      },
    });

    runtime.clearSealDestination();
    const outcome1 = await wave1.commitWave(newSink());
    await wave1.settled();

    // BOTH contributions requeued; the event reported ONCE; nothing
    // marked consequenced; no intent landed.
    expect(outcome1.requeuedEventIds).toEqual(["e-nav"]);
    expect(outcome1.committedEventIds).toEqual([]);
    expect(outcome1.dispositions).toEqual([
      { kind: "requeued" },
      { kind: "requeued" },
    ]);
    const storedAfter1 = Engine.readState(engine, {
      id: SERVER_EXECUTION_EFFECTS_DOC_ID,
      scopeKey: actorKey,
    })?.document?.value as SessionEffectsDocValue | undefined;
    expect(storedAfter1?.entries ?? []).toEqual([]);

    // The later wave retries the WHOLE event: consequence + intent land
    // exactly once, converging against the rival's value. The serving loop
    // re-drains a requeued event once its replica has taken the rival's
    // commit (§3d's catch-up gate); this fixture has no loop, so it pulls
    // the doc itself before the replay reads it.
    await takeFromStore(y);
    const wave2 = newWave({ lease });
    runtime.installSealDestination(wave2);
    await runEvent();
    runtime.clearSealDestination();
    const outcome2 = await wave2.commitWave(newSink());
    await wave2.settled();

    expect(outcome2.aborted).toBeUndefined();
    expect(outcome2.committedEventIds).toEqual(["e-nav"]);
    expect(outcome2.requeuedEventIds).toEqual([]);
    // The re-run's consequence landed exactly once, over the rival's value
    // the replay read.
    const yDoc = Engine.read(engine, { id: yLink.id })?.value as
      | { value?: number }
      | undefined;
    expect(yDoc?.value).toBe(1001);
    const storedAfter2 = Engine.readState(engine, {
      id: SERVER_EXECUTION_EFFECTS_DOC_ID,
      scopeKey: actorKey,
    })?.document?.value as SessionEffectsDocValue | undefined;
    expect(storedAfter2?.entries?.length).toBe(1);
    expect(storedAfter2?.entries?.[0].nonce).toBe("nav:fold-test");
    expect(typeof storedAfter2?.entries?.[0].issuedIn).toBe("number");
  });

  it("rebases a commuting consequence instead of requeueing (field-level merge)", async () => {
    const lease = await liveLease();

    // Seed a structured doc, then patch disjoint fields concurrently.
    const doc = runtime.getCell<{ a: number; b: number }>(
      space,
      "wave-rebase",
      undefined,
    );
    const seedTx = runtime.edit();
    doc.withTx(seedTx).set({ a: 1, b: 1 });
    expect((await seedTx.commit().settled).error).toBeUndefined();

    const wave = newWave({ lease });
    runtime.installSealDestination(wave);
    const tx = runtime.edit();
    stampWaveRunContext(tx, {
      actionId: "handle-a",
      kind: "event-handler",
      eventId: "e-rebase",
      acting: { user: "did:key:alice" },
    });
    doc.withTx(tx).key("a").set(2);
    expect((await tx.commit().settled).error).toBeUndefined();
    runtime.clearSealDestination();

    // The rival touches ONLY /value/b — disjoint from the handler's
    // /value/a patch, so the consequence commutes and rebases.
    const link = doc.getAsNormalizedFullLink();
    Engine.applyCommit(engine, {
      sessionId: "rival-session",
      principal: "user:rival",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "patch",
          id: link.id,
          patches: [{ op: "replace", path: "/value/b", value: 50 }],
        }],
      },
    });

    const outcome = await wave.commitWave(newSink());
    await wave.settled();

    expect(outcome.aborted).toBeUndefined();
    expect(outcome.requeuedEventIds).toEqual([]);
    expect(outcome.committedEventIds).toEqual(["e-rebase"]);
    // Both writes survive: the rival's b and the rebased consequence's a.
    const stored = Engine.readState(engine, { id: link.id });
    expect(stored?.document).toEqual({ value: { a: 2, b: 50 } });
  });

  it("rebases an event's consequence mark against a CONCURRENT tail append to the same stream sidecar (§3d's stream-sidecar refinement)", async () => {
    // The sidecar's two writers meet at `/value/entries`: the loop marks
    // the entry it just processed, and a delivery appends a new one. The
    // general prefix-overlap rule reads that as a conflict — an
    // index-addressed mark sits under the appended-to array — and would
    // requeue every event whose stream took a concurrent fire. A tail
    // append creates only NEW indices, so the two commute.

    const streamLink = { id: "of:sidecar-rebase-stream", path: ["stream"] };
    const sidecarId = streamEntriesDocId(streamLink);
    const deliver = (eventId: string, localSeq: number) =>
      server.commitDelegatedAppend({
        targetSpace: space,
        targetStream: sidecarId,
        targetStreamLink: streamLink,
        eventId,
        payload: { via: "sidecar rebase" },
        actingPrincipal: "did:key:alice",
        actingSession: "sidecar-rebase-session",
        capabilityRef: "cap-sidecar-rebase",
        sessionId: `service:${space}`,
        localSeq,
      });

    // The event under processing: one durable entry at index 0.
    expect((await deliver("e-marked", 900_001)).deduped).toBe(false);
    // Loaded before the mark, as the drain leaves it: a write against an
    // unloaded doc commits as a whole-doc set, and only a patch can
    // commute with anything.
    await runtime.getCellFromLink({
      space,
      id: sidecarId as never,
      scope: "space",
      path: [],
    }).sync();

    const lease = await liveLease();
    const wave = newWave({ lease });
    runtime.installSealDestination(wave);
    const tx = runtime.edit();
    stampWaveRunContext(tx, {
      actionId: "sidecar-handler",
      kind: "event-handler",
      eventId: "e-marked",
      acting: { user: "did:key:alice" },
    });
    // The consequence mark, written exactly as the dispatch writes it:
    // the handler's own tx carries `entries/<index>/consequenced`.
    runtime.getCellFromLink<boolean>({
      space,
      id: sidecarId as never,
      scope: "space",
      path: ["entries", "0", "consequenced"],
    }).withTx(tx).set(true);
    expect((await tx.commit().settled).error).toBeUndefined();
    runtime.clearSealDestination();

    // The concurrent writer: a second event delivered onto the same
    // stream after the wave's basis — a tail append at `/value/entries`,
    // the only shape the sidecar admits from anyone but the loop.
    expect((await deliver("e-appended", 900_002)).deduped).toBe(false);

    const outcome = await wave.commitWave(newSink());
    await wave.settled();

    expect(outcome.aborted).toBeUndefined();
    expect(outcome.requeuedEventIds).toEqual([]);
    expect(outcome.committedEventIds).toEqual(["e-marked"]);
    // Both survive: the appended entry AND the mark on the entry that
    // was already there.
    const stored = Engine.readState(engine, { id: sidecarId })?.document
      ?.value as {
        entries?: Array<{ eventId?: string; consequenced?: boolean }>;
      } | undefined;
    expect(stored?.entries?.map((entry) => entry.eventId)).toEqual([
      "e-marked",
      "e-appended",
    ]);
    expect(stored?.entries?.[0].consequenced).toBe(true);
    expect(stored?.entries?.[1].consequenced).toBeUndefined();
  });

  describe("an event consequence a later write overwrites", () => {
    // The session that fired an event writes over the event's speculative
    // echo — a user typing into the edit form a click just opened — and the
    // event's authoritative consequence then lands after that write. A
    // handler whose run read `draft` before that write reached the serving
    // replica is requeued first (§3d's stale-read check), and its replay
    // finds the write below the wave's basis, where the supersession rule
    // meets it. The handler here seeds `draft`, which the user overwrites,
    // and sets `editing`, which nobody touches. The serving loop re-drains
    // a requeued event once its replica has taken the staling commit; this
    // fixture has no loop, so a case pulls `draft` itself where the loop
    // would have waited.

    type Draft = { name: string; bio: string };

    const firing = { user: "did:key:alice", session: "sess-fire" };

    const seedDocs = async () => {
      const draft = runtime.getCell<Draft>(space, "wave-draft", undefined);
      const editing = runtime.getCell<boolean>(
        space,
        "wave-editing",
        undefined,
      );
      const seedTx = runtime.edit();
      draft.withTx(seedTx).set({ name: "", bio: "" });
      editing.withTx(seedTx).set(false);
      expect((await seedTx.commit().settled).error).toBeUndefined();
      // The event's durable entry stands at this seq: every write below
      // comes after the event was fired.
      return { draft, editing, eventSeq: Engine.serverSeq(engine) };
    };

    const sealConsequence = async (
      wave: WaveAccumulator,
      docs: Awaited<ReturnType<typeof seedDocs>>,
      writeDraft: (tx: IExtendedStorageTransaction) => void = (tx) =>
        docs.draft.withTx(tx).set({ name: "Ada", bio: "Countess" }),
    ) => {
      runtime.installSealDestination(wave);
      const tx = runtime.edit();
      stampWaveRunContext(tx, {
        actionId: "start-editing",
        kind: "event-handler",
        eventId: "e-edit",
        acting: firing,
        streamEntry: {
          sidecarId: "stream-edit",
          index: 0,
          seq: docs.eventSeq,
        },
      });
      writeDraft(tx);
      docs.editing.withTx(tx).set(true);
      expect((await tx.commit().settled).error).toBeUndefined();
      runtime.clearSealDestination();
    };

    const overwriteDraft = (
      docs: Awaited<ReturnType<typeof seedDocs>>,
      session: string,
      path: string,
      value: string | Draft,
    ) => {
      Engine.applyCommit(engine, {
        sessionId: session,
        principal: firing.user,
        commit: {
          localSeq: 1,
          reads: { confirmed: [], pending: [] },
          operations: [{
            op: "patch",
            id: docs.draft.getAsNormalizedFullLink().id,
            patches: [{ op: "replace", path, value }],
          }],
        },
      });
    };

    const stored = (cell: { getAsNormalizedFullLink(): { id: string } }) =>
      Engine.readState(engine, { id: cell.getAsNormalizedFullLink().id })
        ?.document;

    const typed: Draft = { name: "Grace", bio: "Admiral" };

    it("drops the consequence's write to a doc the firing session overwrote before the wave opened, and commits the rest of it", async () => {
      const lease = await liveLease();
      const docs = await seedDocs();
      overwriteDraft(docs, firing.session, "/value", typed);
      await takeFromStore(docs.draft);

      const wave = newWave({ lease });
      await sealConsequence(wave, docs);
      const outcome = await wave.commitWave(newSink());
      await wave.settled();

      expect(stored(docs.draft)).toEqual({ value: typed });
      expect(stored(docs.editing)).toEqual({ value: true });
      expect(outcome.dispositions[0]).toEqual({
        kind: "partially-dropped",
        droppedOps: 1,
      });
      expect(outcome.committedEventIds).toEqual(["e-edit"]);
      expect(outcome.requeuedEventIds).toEqual([]);
    });

    it("leaves the serving runtime reading the consequence's other writes when the wave drops a doc the firing session overwrote", async () => {
      const lease = await liveLease();
      const docs = await seedDocs();
      overwriteDraft(docs, firing.session, "/value", typed);
      await takeFromStore(docs.draft, docs.editing);
      const drafts: Draft[] = [];
      const cancel = docs.draft.sink((draft) => {
        drafts.push({ ...draft });
      });

      const wave = newWave({ lease });
      await sealConsequence(wave, docs);
      await runtime.idle();
      expect(drafts.at(-1)).toEqual({ name: "Ada", bio: "Countess" });
      const outcome = await wave.commitWave(newSink());
      await wave.settled();
      await runtime.idle();
      cancel();

      expect(outcome.dispositions[0]).toEqual({
        kind: "partially-dropped",
        droppedOps: 1,
      });
      expect(stored(docs.editing)).toEqual({ value: true });
      expect(docs.draft.get()).toEqual(typed);
      expect(docs.editing.get()).toBe(true);
      // A reader of the dropped draft is told it rolled back.
      expect(drafts.at(-1)).toEqual(typed);
    });

    it("requeues the consequence when the firing session overwrote a doc it read mid-wave, and drops that write when the replay lands", async () => {
      const lease = await liveLease();
      const docs = await seedDocs();

      const wave = newWave({ lease });
      await sealConsequence(wave, docs);
      overwriteDraft(docs, firing.session, "/value", typed);
      const outcome = await wave.commitWave(newSink());
      await wave.settled();

      expect(outcome.requeuedEventIds).toEqual(["e-edit"]);
      expect(outcome.committedEventIds).toEqual([]);
      expect(stored(docs.draft)).toEqual({ value: typed });
      expect(stored(docs.editing)).toEqual({ value: false });

      await takeFromStore(docs.draft);
      const replay = newWave({ lease });
      await sealConsequence(replay, docs);
      const replayed = await replay.commitWave(newSink());
      await replay.settled();

      expect(stored(docs.draft)).toEqual({ value: typed });
      expect(stored(docs.editing)).toEqual({ value: true });
      expect(replayed.dispositions[0]).toEqual({
        kind: "partially-dropped",
        droppedOps: 1,
      });
      expect(replayed.committedEventIds).toEqual(["e-edit"]);
      expect(replayed.requeuedEventIds).toEqual([]);
    });

    it("commits the consequence over a doc another session overwrote after the event", async () => {
      const lease = await liveLease();
      const docs = await seedDocs();
      overwriteDraft(docs, "sess-other", "/value", typed);
      await takeFromStore(docs.draft);

      const wave = newWave({ lease });
      await sealConsequence(wave, docs);
      const outcome = await wave.commitWave(newSink());
      await wave.settled();

      expect(stored(docs.draft)).toEqual({
        value: { name: "Ada", bio: "Countess" },
      });
      expect(outcome.dispositions[0]).toEqual({ kind: "committed" });
      expect(outcome.committedEventIds).toEqual(["e-edit"]);
    });

    it("drops only the patches of the consequence the firing session overwrote, and commits its other patches to the doc", async () => {
      const lease = await liveLease();
      const docs = await seedDocs();
      overwriteDraft(docs, firing.session, "/value/name", "Grace");
      await takeFromStore(docs.draft);

      const wave = newWave({ lease });
      await sealConsequence(wave, docs);
      const outcome = await wave.commitWave(newSink());
      await wave.settled();

      expect(stored(docs.draft)).toEqual({
        value: { name: "Grace", bio: "Countess" },
      });
      expect(stored(docs.editing)).toEqual({ value: true });
      expect(outcome.dispositions[0]).toEqual({
        kind: "partially-dropped",
        droppedOps: 1,
      });
      expect(outcome.committedEventIds).toEqual(["e-edit"]);
    });

    it("leaves the serving runtime reading the consequence's other patches when the wave drops a patch the firing session overwrote", async () => {
      const lease = await liveLease();
      const docs = await seedDocs();
      overwriteDraft(docs, firing.session, "/value/name", "Grace");
      await takeFromStore(docs.draft, docs.editing);

      const wave = newWave({ lease });
      await sealConsequence(wave, docs);
      const outcome = await wave.commitWave(newSink());
      await wave.settled();
      await runtime.idle();

      expect(outcome.dispositions[0]).toEqual({
        kind: "partially-dropped",
        droppedOps: 1,
      });
      expect(stored(docs.draft)).toEqual({
        value: { name: "Grace", bio: "Countess" },
      });
      expect(docs.draft.get()).toEqual({ name: "Grace", bio: "Countess" });
      expect(docs.editing.get()).toBe(true);
    });

    it("requeues the consequence when the firing session overwrote one of its paths mid-wave, and drops only that patch when the replay lands", async () => {
      const lease = await liveLease();
      const docs = await seedDocs();

      const wave = newWave({ lease });
      await sealConsequence(wave, docs);
      overwriteDraft(docs, firing.session, "/value/name", "Grace");
      const outcome = await wave.commitWave(newSink());
      await wave.settled();

      expect(outcome.requeuedEventIds).toEqual(["e-edit"]);
      expect(stored(docs.draft)).toEqual({ value: { name: "Grace", bio: "" } });
      expect(stored(docs.editing)).toEqual({ value: false });

      await takeFromStore(docs.draft);
      const replay = newWave({ lease });
      await sealConsequence(replay, docs);
      const replayed = await replay.commitWave(newSink());
      await replay.settled();

      expect(stored(docs.draft)).toEqual({
        value: { name: "Grace", bio: "Countess" },
      });
      expect(stored(docs.editing)).toEqual({ value: true });
      expect(replayed.dispositions[0]).toEqual({
        kind: "partially-dropped",
        droppedOps: 1,
      });
      expect(replayed.committedEventIds).toEqual(["e-edit"]);
      expect(replayed.requeuedEventIds).toEqual([]);
    });

    it("drops the consequence's writes to both paths of a value the firing session moved", async () => {
      const lease = await liveLease();
      const docs = await seedDocs();
      Engine.applyCommit(engine, {
        sessionId: firing.session,
        principal: firing.user,
        commit: {
          localSeq: 1,
          reads: { confirmed: [], pending: [] },
          operations: [{
            op: "patch",
            id: docs.draft.getAsNormalizedFullLink().id,
            patches: [{ op: "move", from: "/value/bio", path: "/value/name" }],
          }],
        },
      });
      await takeFromStore(docs.draft);

      const wave = newWave({ lease });
      await sealConsequence(wave, docs);
      const outcome = await wave.commitWave(newSink());
      await wave.settled();

      expect(stored(docs.draft)).toEqual({ value: { name: "" } });
      expect(stored(docs.editing)).toEqual({ value: true });
      expect(outcome.committedEventIds).toEqual(["e-edit"]);
    });

    it("commits a consequence write to a path above the one the firing session overwrote", async () => {
      const lease = await liveLease();
      const docs = await seedDocs();
      overwriteDraft(docs, firing.session, "/value/name", "Grace");

      const wave = newWave({ lease });
      // A raw write of the whole value, which commits as one write at
      // `/value` rather than as a patch per field.
      await sealConsequence(wave, docs, (tx) =>
        tx.writeOrThrow(
          {
            space,
            id: docs.draft.getAsNormalizedFullLink().id,
            type: "application/json",
            path: ["value"],
          },
          { name: "Ada", bio: "Countess" },
        ));
      const outcome = await wave.commitWave(newSink());
      await wave.settled();

      expect(stored(docs.draft)).toEqual({
        value: { name: "Ada", bio: "Countess" },
      });
      expect(outcome.dispositions[0]).toEqual({ kind: "committed" });
      expect(outcome.committedEventIds).toEqual(["e-edit"]);
    });
  });

  it("aborts the wave commit when the lease tenure ended (work sealed under an ended tenure never commits)", async () => {
    const cycle = new ExecutionLeaseCycle({
      leases: engine.executionLeases,
      space,
      holder: executionLeaseHolder(`service:${space}`),
    });
    expect(await cycle.acquire()).toBe(true);

    const wave = newWave({ lease: cycle });
    runtime.installSealDestination(wave);
    const cell = runtime.getCell<{ value: number }>(
      space,
      "wave-tenure",
      undefined,
    );
    const tx = runtime.edit();
    stampWaveRunContext(tx, {
      actionId: "handle-late",
      kind: "event-handler",
      eventId: "e-late",
    });
    cell.withTx(tx).set({ value: 1 });
    expect((await tx.commit().settled).error).toBeUndefined();
    runtime.clearSealDestination();

    // A park releases the lease and the same process reacquires: a NEW
    // tenure. The release is the stop-committing signal; the in-flight wave
    // aborts (§2's MUST).
    await cycle.release();
    expect(await cycle.acquire()).toBe(true);

    const seqBefore = Engine.serverSeq(engine);
    const outcome = await wave.commitWave(newSink());
    await wave.settled();

    expect(outcome.aborted).toBe("lease-lost");
    expect(outcome.requeuedEventIds).toEqual(["e-late"]);
    expect(Engine.serverSeq(engine)).toBe(seqBefore);
  });

  it("commits multi-space seals foreign-first and withholds the home commit on a foreign failure (protocol.md §2b)", async () => {
    const foreignSigner = await Identity.fromPassphrase("wave foreign space");
    const foreign = foreignSigner.did() as MemorySpace;
    const foreignEngine = await server.engineForSpace(foreign);
    seedGenesisAcl(foreignEngine, foreign);
    const lease = await liveLease();

    const engines = new Map<MemorySpace, Engine.Engine>([
      [space, engine],
      [foreign, foreignEngine],
    ]);

    const runProvisioningWave = async (value: number): Promise<
      {
        wave: WaveAccumulator;
        order: Array<{ space: MemorySpace; home: boolean }>;
      }
    > => {
      const wave = newWave({ lease });
      runtime.installSealDestination(wave);
      const homeCell = runtime.getCell<{ value: number }>(
        space,
        "wave-home-link",
        undefined,
      );
      const foreignCell = runtime.getCell<{ value: number }>(
        foreign,
        "wave-provisioned",
        undefined,
      );
      const tx = runtime.edit();
      stampWaveRunContext(tx, {
        actionId: "provision",
        kind: "event-handler",
        eventId: "e-prov",
        acting: { user: "did:key:alice", session: "sess-1" },
        // The §2b provisioning shape (Phase 5's accept-with-carriage
        // gate): every foreign commit carries acting + grant.
        capabilityRef: "cap:test-grant",
      });
      tx.enableMultiSpaceWrites?.([foreign, space]);
      foreignCell.withTx(tx).set({ value });
      homeCell.withTx(tx).set({ value: value + 1 });
      expect((await tx.commit().settled).error).toBeUndefined();
      runtime.clearSealDestination();
      const order: Array<{ space: MemorySpace; home: boolean }> = [];
      return { wave, order };
    };

    // First: the foreign-first ordering on success.
    {
      const { wave, order } = await runProvisioningWave(1);
      const inner = new EngineWaveCommitSink({
        engineFor: (s) => engines.get(s)!,
        sessionId: executionLeaseHolder(`service:${space}`),
      });
      const recordingSink: WaveCommitSink = {
        currentHeads: (s, docs) => inner.currentHeads(s, docs),
        concurrentWritePaths: (s, doc, since) =>
          inner.concurrentWritePaths(s, doc, since),
        commitWave: (batch) => {
          order.push({ space: batch.space, home: batch.home });
          return inner.commitWave(batch);
        },
      };
      const outcome = await wave.commitWave(recordingSink);
      await wave.settled();
      expect(outcome.aborted).toBeUndefined();
      expect(order).toEqual([
        { space: foreign, home: false },
        { space, home: true },
      ]);
      // The foreign commit is authored-class; the home commit derived.
      const foreignClass = foreignEngine.database.prepare(
        `SELECT class FROM "commit" ORDER BY seq DESC LIMIT 1`,
      ).get() as { class: string };
      expect(foreignClass.class).toBe("authored");
    }

    // Then: a foreign failure withholds the home commit and requeues.
    {
      const { wave } = await runProvisioningWave(10);
      const inner = new EngineWaveCommitSink({
        engineFor: (s) => engines.get(s)!,
        sessionId: executionLeaseHolder(`service:${space}`),
      });
      const failingSink: WaveCommitSink = {
        currentHeads: (s, docs) => inner.currentHeads(s, docs),
        concurrentWritePaths: (s, doc, since) =>
          inner.concurrentWritePaths(s, doc, since),
        commitWave: (
          batch,
        ): Promise<Result<{ seq: number }, WaveCommitRejection>> => {
          if (!batch.home) {
            return Promise.resolve({
              error: {
                name: "WaveCommitRejected",
                message: "injected foreign failure",
              },
            });
          }
          return inner.commitWave(batch);
        },
      };
      const homeSeqBefore = Engine.serverSeq(engine);
      const outcome = await wave.commitWave(failingSink);
      await wave.settled();
      // The refused batch carries the one event's writes, so that event
      // withdraws whole, and the wave has nothing left to commit.
      expect(outcome.aborted).toBeUndefined();
      expect(outcome.requeuedEventIds).toEqual(["e-prov"]);
      expect(outcome.committedEventIds).toEqual([]);
      // The home commit never landed: the event stays unconsequenced and
      // replays (§2b).
      expect(Engine.serverSeq(engine)).toBe(homeSeqBefore);
    }
  });

  it("isolates a refused foreign batch to the event whose write it refuses, and commits the other event's crossing and home writes", async () => {
    const foreignSigner = await Identity.fromPassphrase(
      "wave foreign isolation",
    );
    const foreign = foreignSigner.did() as MemorySpace;
    const foreignEngine = await server.engineForSpace(foreign);
    seedGenesisAcl(foreignEngine, foreign);
    const lease = await liveLease();
    const engines = new Map<MemorySpace, Engine.Engine>([
      [space, engine],
      [foreign, foreignEngine],
    ]);

    const wave = newWave({ lease });
    runtime.installSealDestination(wave);
    const crossing = async (eventId: string) => {
      const foreignCell = runtime.getCell<{ value: number }>(
        foreign,
        `isolation-foreign-${eventId}`,
        undefined,
      );
      const homeCell = runtime.getCell<{ value: number }>(
        space,
        `isolation-home-${eventId}`,
        undefined,
      );
      const tx = runtime.edit();
      stampWaveRunContext(tx, {
        actionId: `provision/${eventId}`,
        kind: "event-handler",
        eventId,
        acting: { user: "did:key:alice", session: "sess-1" },
        capabilityRef: "cap:test-grant",
      });
      tx.enableMultiSpaceWrites?.([foreign, space]);
      foreignCell.withTx(tx).set({ value: 1 });
      homeCell.withTx(tx).set({ value: 2 });
      expect((await tx.commit().settled).error).toBeUndefined();
      return {
        foreignId: foreignCell.getAsNormalizedFullLink().id,
        homeId: homeCell.getAsNormalizedFullLink().id,
      };
    };
    const good = await crossing("e-good");
    const bad = await crossing("e-bad");
    runtime.clearSealDestination();

    // The owner refuses, naming no operation, any batch carrying the bad
    // event's crossing, as a route answers for an owner's refusal.
    const inner = new EngineWaveCommitSink({
      engineFor: (s) => engines.get(s)!,
      sessionId: executionLeaseHolder(`service:${space}`),
    });
    const foreignAttempts: number[] = [];
    const refusingSink: WaveCommitSink = {
      currentHeads: (s, docs) => inner.currentHeads(s, docs),
      concurrentWritePaths: (s, doc, since) =>
        inner.concurrentWritePaths(s, doc, since),
      commitWave: (
        batch,
      ): Promise<Result<{ seq: number }, WaveCommitRejection>> => {
        if (!batch.home) foreignAttempts.push(batch.operations.length);
        if (
          !batch.home &&
          batch.operations.some((op) => "id" in op && op.id === bad.foreignId)
        ) {
          return Promise.resolve({
            error: {
              name: "WaveCommitRejected",
              message: "injected foreign refusal",
            },
          });
        }
        return inner.commitWave(batch);
      },
    };
    const outcome = await wave.commitWave(refusingSink);
    await wave.settled();

    expect(outcome.aborted).toBeUndefined();
    expect(foreignAttempts).toEqual([2, 1]);
    expect(outcome.committedEventIds).toEqual(["e-good"]);
    expect(outcome.requeuedEventIds).toEqual(["e-bad"]);
    expect(outcome.isolatedRejections).toEqual([]);
    const head = (target: Engine.Engine, id: string) =>
      Engine.selectDocHead(target, { id, scopeKey: "space" });
    expect(head(foreignEngine, good.foreignId)).toBeGreaterThan(0);
    expect(head(engine, good.homeId)).toBeGreaterThan(0);
    expect(head(foreignEngine, bad.foreignId)).toBe(0);
    expect(head(engine, bad.homeId)).toBe(0);
  });

  describe("given a refused foreign batch carrying one event's writes", () => {
    /**
     * Seals, into a new wave, a served event that writes into a foreign
     * space and its home, and a home-only event beside it; commits the wave
     * to a sink that refuses every foreign batch with `rejection`. Returns
     * the outcome and the head of each event's home document.
     */
    const commitRefusedCrossing = async (rejection: WaveCommitRejection) => {
      const foreignSigner = await Identity.fromPassphrase(
        "wave foreign single unit",
      );
      const foreign = foreignSigner.did() as MemorySpace;
      const foreignEngine = await server.engineForSpace(foreign);
      seedGenesisAcl(foreignEngine, foreign);
      const lease = await liveLease();
      const engines = new Map<MemorySpace, Engine.Engine>([
        [space, engine],
        [foreign, foreignEngine],
      ]);
      const wave = newWave({ lease });
      runtime.installSealDestination(wave);
      const streamEntry = {
        sidecarId: "of:single-unit-sidecar",
        index: 0,
        seq: 2,
      };
      const crossingHome = runtime.getCell<{ value: number }>(
        space,
        "single-unit-crossing-home",
        undefined,
      );
      const crossingTx = runtime.edit();
      stampWaveRunContext(crossingTx, {
        actionId: "provision/crossing",
        kind: "event-handler",
        eventId: "e-crossing",
        streamEntry,
        acting: { user: "did:key:alice", session: "sess-1" },
        capabilityRef: "cap:test-grant",
      });
      crossingTx.enableMultiSpaceWrites?.([foreign, space]);
      runtime.getCell<{ value: number }>(
        foreign,
        "single-unit-crossing-foreign",
        undefined,
      ).withTx(crossingTx).set({ value: 1 });
      crossingHome.withTx(crossingTx).set({ value: 2 });
      expect((await crossingTx.commit().settled).error).toBeUndefined();
      const homeOnly = runtime.getCell<{ value: number }>(
        space,
        "single-unit-home-only",
        undefined,
      );
      const homeTx = runtime.edit();
      stampWaveRunContext(homeTx, {
        actionId: "handle/home-only",
        kind: "event-handler",
        eventId: "e-home",
      });
      homeOnly.withTx(homeTx).set({ value: 3 });
      expect((await homeTx.commit().settled).error).toBeUndefined();
      runtime.clearSealDestination();

      const inner = new EngineWaveCommitSink({
        engineFor: (s) => engines.get(s)!,
        sessionId: executionLeaseHolder(`service:${space}`),
      });
      const refusingSink: WaveCommitSink = {
        currentHeads: (s, docs) => inner.currentHeads(s, docs),
        concurrentWritePaths: (s, doc, since) =>
          inner.concurrentWritePaths(s, doc, since),
        commitWave: (
          batch,
        ): Promise<Result<{ seq: number }, WaveCommitRejection>> =>
          batch.home
            ? inner.commitWave(batch)
            : Promise.resolve({ error: rejection }),
      };
      const outcome = await wave.commitWave(refusingSink);
      await wave.settled();
      const head = (cell: typeof homeOnly) =>
        Engine.selectDocHead(engine, {
          id: cell.getAsNormalizedFullLink().id,
          scopeKey: "space",
        });
      return {
        outcome,
        streamEntry,
        crossingHead: head(crossingHome),
        homeOnlyHead: head(homeOnly),
      };
    };

    it("withdraws that event, holds it to the failed-state budget, and commits the event beside it, given a refusal naming no operation", async () => {
      const { outcome, streamEntry, crossingHead, homeOnlyHead } =
        await commitRefusedCrossing({
          name: "WaveCommitRejected",
          message: "injected foreign refusal",
        });

      expect(outcome.aborted).toBeUndefined();
      expect(outcome.requeuedEventIds).toEqual(["e-crossing"]);
      expect(outcome.committedEventIds).toEqual(["e-home"]);
      expect(outcome.isolatedRejections).toEqual([
        { eventId: "e-crossing", streamEntry },
      ]);
      expect(outcome.provenNoCommitDeliveryFailures).toEqual([]);
      expect(crossingHead).toBe(0);
      expect(homeOnlyHead).toBeGreaterThan(0);
    });

    it("ends that event as a deterministic refusal, given a terminal refusal naming its operation", async () => {
      const { outcome, streamEntry, homeOnlyHead } =
        await commitRefusedCrossing({
          name: "AclDocumentWriteRefused",
          message: "injected foreign ACL refusal",
          failedOperation: 0,
        });

      expect(outcome.aborted).toBeUndefined();
      expect(outcome.committedEventIds).toEqual(["e-home"]);
      expect(outcome.isolatedRejections).toEqual([]);
      expect(outcome.provenNoCommitDeliveryFailures).toEqual([{
        eventId: "e-crossing",
        streamEntry,
        failureClass: "protocol",
        recoveryEpoch: "acl-document-write",
        permanentEvidence: true,
      }]);
      expect(homeOnlyHead).toBeGreaterThan(0);
    });

    it("holds that event to the failed-state budget, given a terminal refusal naming an operation the batch does not hold", async () => {
      const { outcome, streamEntry } = await commitRefusedCrossing({
        name: "AclDocumentWriteRefused",
        message: "injected foreign ACL refusal",
        failedOperation: 99,
      });

      expect(outcome.provenNoCommitDeliveryFailures).toEqual([]);
      expect(outcome.isolatedRejections).toEqual([
        { eventId: "e-crossing", streamEntry },
      ]);
    });
  });

  it("records the served event of a wave whose one unit the sink refuses naming no operation", async () => {
    const lease = await liveLease();
    const wave = newWave({ lease });
    runtime.installSealDestination(wave);
    const cell = runtime.getCell<{ value: number }>(
      space,
      "isolation-alone",
      undefined,
    );
    const streamEntry = { sidecarId: "of:isolation-sidecar", index: 0, seq: 2 };
    const tx = runtime.edit();
    stampWaveRunContext(tx, {
      actionId: "handle-alone",
      kind: "event-handler",
      eventId: "e-alone",
      streamEntry,
    });
    cell.withTx(tx).set({ value: 1 });
    expect((await tx.commit().settled).error).toBeUndefined();
    runtime.clearSealDestination();

    const inner = newSink();
    const refusingSink: WaveCommitSink = {
      currentHeads: (s, docs) => inner.currentHeads(s, docs),
      concurrentWritePaths: (s, doc, since) =>
        inner.concurrentWritePaths(s, doc, since),
      commitWave: (): Promise<Result<{ seq: number }, WaveCommitRejection>> =>
        Promise.resolve({
          error: {
            name: "WaveCommitRejected",
            message: "injected untyped refusal",
          },
        }),
    };
    const seqBefore = Engine.serverSeq(engine);
    const outcome = await wave.commitWave(refusingSink);
    await wave.settled();

    expect(outcome.aborted).toBe("rejected");
    expect(outcome.requeuedEventIds).toEqual(["e-alone"]);
    expect(outcome.isolatedRejections).toEqual([
      { eventId: "e-alone", streamEntry },
    ]);
    expect(outcome.provenNoCommitDeliveryFailures).toEqual([]);
    expect(Engine.serverSeq(engine)).toBe(seqBefore);
  });

  it("an unresolvable foreign space withdraws exactly its own crossings: the handler requeues, the derivation drops, a home-only contribution commits, and no batch reaches the failed space (protocol.md §2b; the F1b fix)", async () => {
    // What a wave is carrying when a foreign space fails decides which
    // arms of the withdrawal run: the requeue arm needs a handler that
    // crossed into that space, the drop arm needs a derivation that
    // crossed, and the skip arm needs a contribution that stayed home.
    // A test driving the serving loop gets whichever of the three
    // happen to seal into one wave, so this one builds the wave itself
    // and puts all three in it.
    const foreignSigner = await Identity.fromPassphrase(
      "wave foreign unresolvable",
    );
    const foreign = foreignSigner.did() as MemorySpace;
    const foreignEngine = await server.engineForSpace(foreign);
    seedGenesisAcl(foreignEngine, foreign);
    const lease = await liveLease();

    const wave = newWave({ lease });
    runtime.installSealDestination(wave);

    // The crossing handler: a §2b provisioning run with a home write of
    // its own, so its withdrawal is visible in both spaces.
    const handlerForeign = runtime.getCell<{ value: number }>(
      foreign,
      "f1b-handler-foreign",
      undefined,
    );
    const handlerHome = runtime.getCell<{ value: number }>(
      space,
      "f1b-handler-home",
      undefined,
    );
    const handlerTx = runtime.edit();
    stampWaveRunContext(handlerTx, {
      actionId: "provision/handler",
      kind: "event-handler",
      eventId: "e-crossing",
      acting: { user: "did:key:alice", session: "sess-1" },
      capabilityRef: "cap:test-grant",
    });
    handlerTx.enableMultiSpaceWrites?.([foreign, space]);
    handlerForeign.withTx(handlerTx).set({ value: 1 });
    handlerHome.withTx(handlerTx).set({ value: 2 });
    expect((await handlerTx.commit().settled).error).toBeUndefined();

    // The crossing derivation: same target space, and no event behind
    // it, so it takes the drop arm rather than the requeue arm.
    const derivationForeign = runtime.getCell<{ value: number }>(
      foreign,
      "f1b-derivation-foreign",
      undefined,
    );
    const derivationHome = runtime.getCell<{ value: number }>(
      space,
      "f1b-derivation-home",
      undefined,
    );
    const derivationTx = runtime.edit();
    stampWaveRunContext(derivationTx, {
      actionId: "derive/crossing",
      kind: "derivation",
      acting: { user: "did:key:alice", session: "sess-1" },
      scopeKeyIdentity: { principal: "did:key:alice", sessionId: "sess-1" },
      capabilityRef: "cap:test-grant",
    });
    derivationTx.enableMultiSpaceWrites?.([foreign, space]);
    derivationForeign.withTx(derivationTx).set({ value: 3 });
    derivationHome.withTx(derivationTx).set({ value: 4 });
    expect((await derivationTx.commit().settled).error).toBeUndefined();

    // The bystander: everything else the wave is carrying. It never
    // touched the failed space and reads nothing the withdrawals take
    // away, so it commits.
    const bystander = runtime.getCell<{ value: number }>(
      space,
      "f1b-bystander",
      undefined,
    );
    const bystanderTx = runtime.edit();
    stampWaveRunContext(bystanderTx, {
      actionId: "derive/bystander",
      kind: "derivation",
    });
    bystander.withTx(bystanderTx).set({ value: 5 });
    expect((await bystanderTx.commit().settled).error).toBeUndefined();
    runtime.clearSealDestination();

    wave.failForeignSpace(foreign, "engine open failed (test)");

    // The sink stands in for the serving loop's own, which reaches the
    // failed space through an engine lookup that has nothing to return:
    // a batch built for it can only be refused, and the refusal aborts
    // the wave. The recorded spaces say whether one was built at all.
    const foreignSeqBefore = Engine.serverSeq(foreignEngine);
    const inner = newSink();
    const committedSpaces: MemorySpace[] = [];
    const recordingSink: WaveCommitSink = {
      currentHeads: (s, docs) => inner.currentHeads(s, docs),
      concurrentWritePaths: (s, doc, since) =>
        inner.concurrentWritePaths(s, doc, since),
      commitWave: (
        batch,
      ): Promise<Result<{ seq: number }, WaveCommitRejection>> => {
        committedSpaces.push(batch.space);
        if (batch.space !== space) {
          return Promise.resolve({
            error: {
              name: "WaveCommitRejected",
              message: `no resolved co-hosted engine for ${batch.space}`,
            },
          });
        }
        return inner.commitWave(batch);
      },
    };
    const outcome = await wave.commitWave(recordingSink);
    await wave.settled();

    expect(outcome.aborted).toBeUndefined();
    expect(outcome.dispositions).toEqual([
      { kind: "requeued" },
      { kind: "dropped" },
      { kind: "committed" },
    ]);
    // The handler's event stays pending and replays; the derivation is
    // recomputed on demand, and its one withdrawn home write is counted.
    expect(outcome.requeuedEventIds).toEqual(["e-crossing"]);
    expect(outcome.dependencyDroppedWrites).toBe(1);

    // Nothing reached the failed space, and at home only the bystander's
    // write landed.
    expect(committedSpaces).toEqual([space]);
    expect(Engine.serverSeq(foreignEngine)).toBe(foreignSeqBefore);
    expect(
      Engine.selectDocHead(engine, {
        id: handlerHome.getAsNormalizedFullLink().id,
        scopeKey: "space",
      }),
    ).toBe(0);
    expect(
      Engine.selectDocHead(engine, {
        id: derivationHome.getAsNormalizedFullLink().id,
        scopeKey: "space",
      }),
    ).toBe(0);
    expect(
      Engine.selectDocHead(engine, {
        id: bystander.getAsNormalizedFullLink().id,
        scopeKey: "space",
      }),
    ).toBeGreaterThan(0);
  });

  it("refuses a foreign-space write at ACCUMULATION on the default posture: the action fails loudly and counted, the wave survives (serving-loop.md §3d, RULED 2026-08-14 (c))", async () => {
    // The lunch-wall trigger, at its ruled seat: a serving runtime's
    // wish materialization resolves against the RUNTIME's home space —
    // the SERVICE identity's — and its writes ride the wave into a
    // foreign space. Pre-ruling those writes sealed fine and the WHOLE
    // WAVE died later at the commit step's #foreignEngineFor guard
    // (loop-failed → park: the space outage). Ruled (c): the refusal
    // moves to ACCUMULATION — action-scoped (only the writing action
    // fails), loud, counted; the wave commits everything else. The
    // commit-step guard stays as backstop.
    const foreignSigner = await Identity.fromPassphrase(
      "wave foreign refusal",
    );
    const foreign = foreignSigner.did() as MemorySpace;
    const lease = await liveLease();
    const refusals: { space: MemorySpace; actionId?: string }[] = [];
    const wave = new WaveAccumulator({
      space,
      basisSeq: Engine.serverSeq(engine),
      scopeKeyIdentity: {
        principal: signer.did(),
        sessionId: "wave-refusal-session",
      },
      replicaFor: (s) => storageManager.open(s).replica,
      lease,
      onForeignWriteRefusal: (info) => refusals.push(info),
    });
    runtime.installSealDestination(wave);

    // The trigger shape: a single-space tx whose writes target the
    // foreign space outright (the profile-bootstrap shape).
    const foreignCell = runtime.getCell<{ value: number }>(
      foreign,
      "refusal-foreign-doc",
      undefined,
    );
    const tx = runtime.edit();
    stampWaveRunContext(tx, {
      actionId: "wish/profile-materialize",
      kind: "derivation",
    });
    foreignCell.withTx(tx).set({ value: 1 });
    const committed = await tx.commit().settled;
    expect(committed.error).toBeDefined();
    expect(committed.error!.message).toContain("foreign-space write");
    expect(refusals).toEqual([
      { space: foreign, actionId: "wish/profile-materialize" },
    ]);

    // The wave SURVIVES: a clean home-space contribution seals and the
    // wave commits it (pre-ruling the foreign batch reached the commit
    // step and killed the whole wave).
    const homeCell = runtime.getCell<{ value: number }>(
      space,
      "refusal-home-doc",
      undefined,
    );
    const tx2 = runtime.edit();
    stampWaveRunContext(tx2, { actionId: "derive/home", kind: "derivation" });
    homeCell.withTx(tx2).set({ value: 2 });
    expect((await tx2.commit().settled).error).toBeUndefined();
    runtime.clearSealDestination();
    const outcome = await wave.commitWave(newSink());
    await wave.settled();
    expect(outcome.aborted).toBeUndefined();
    expect(outcome.seq).toBeDefined();
    // The home write landed; nothing of the refused action did.
    const homeRow = engine.database.prepare(
      `SELECT COUNT(*) AS n FROM revision WHERE id = :id`,
    ).get({ id: homeCell.getAsNormalizedFullLink().id }) as { n: number };
    expect(homeRow.n).toBeGreaterThanOrEqual(1);
    const foreignRow = engine.database.prepare(
      `SELECT COUNT(*) AS n FROM revision WHERE id = :id`,
    ).get({ id: foreignCell.getAsNormalizedFullLink().id }) as { n: number };
    expect(foreignRow.n).toBe(0);
  });

  it("a multi-space tx under the default posture refuses WHOLE: its already-sealed home writes withdraw, the wave survives (RULED 2026-08-14 (c))", async () => {
    // Failure isolation is per ACTION (§3d): when the tx's foreign half
    // refuses at accumulation, its home half — sealed earlier in the
    // same tx's commit order — must withdraw with it, and the wave
    // keeps serving everyone else.
    const foreignSigner = await Identity.fromPassphrase(
      "wave foreign refusal multi",
    );
    const foreign = foreignSigner.did() as MemorySpace;
    const lease = await liveLease();
    const wave = new WaveAccumulator({
      space,
      basisSeq: Engine.serverSeq(engine),
      scopeKeyIdentity: {
        principal: signer.did(),
        sessionId: "wave-refusal-multi-session",
      },
      replicaFor: (s) => storageManager.open(s).replica,
      lease,
    });
    runtime.installSealDestination(wave);

    const homeCell = runtime.getCell<{ value: number }>(
      space,
      "refusal-multi-home",
      undefined,
    );
    const foreignCell = runtime.getCell<{ value: number }>(
      foreign,
      "refusal-multi-foreign",
      undefined,
    );
    const tx = runtime.edit();
    stampWaveRunContext(tx, {
      actionId: "provision/multi",
      kind: "event-handler",
      eventId: "e-refused",
      acting: { user: "did:key:alice", session: "sess-1" },
    });
    // HOME FIRST, deliberately: the home half seals into the overlay
    // before the foreign half refuses — pinning the withdrawal.
    tx.enableMultiSpaceWrites?.([space, foreign]);
    homeCell.withTx(tx).set({ value: 1 });
    foreignCell.withTx(tx).set({ value: 2 });
    const committed = await tx.commit().settled;
    expect(committed.error).toBeDefined();
    expect(committed.error!.message).toContain("foreign-space write");

    // The wave still commits a clean later contribution, and the
    // refused action's HOME write never lands (withdrawn at seal).
    const cleanCell = runtime.getCell<{ value: number }>(
      space,
      "refusal-multi-clean",
      undefined,
    );
    const tx2 = runtime.edit();
    stampWaveRunContext(tx2, { actionId: "derive/clean", kind: "derivation" });
    cleanCell.withTx(tx2).set({ value: 3 });
    expect((await tx2.commit().settled).error).toBeUndefined();
    runtime.clearSealDestination();
    const outcome = await wave.commitWave(newSink());
    await wave.settled();
    expect(outcome.aborted).toBeUndefined();
    expect(outcome.seq).toBeDefined();
    const withdrawnHome = engine.database.prepare(
      `SELECT COUNT(*) AS n FROM revision WHERE id = :id`,
    ).get({ id: homeCell.getAsNormalizedFullLink().id }) as { n: number };
    expect(withdrawnHome.n).toBe(0);
    const clean = engine.database.prepare(
      `SELECT COUNT(*) AS n FROM revision WHERE id = :id`,
    ).get({ id: cleanCell.getAsNormalizedFullLink().id }) as { n: number };
    expect(clean.n).toBeGreaterThanOrEqual(1);
  });

  it("folds a reader of a FOREIGN sealed write into the writer's withdrawal (cross-space withdrawn-read closure)", async () => {
    const foreignSigner = await Identity.fromPassphrase("wave foreign closure");
    const foreign = foreignSigner.did() as MemorySpace;
    const foreignEngine = await server.engineForSpace(foreign);
    const lease = await liveLease();
    const engines = new Map<MemorySpace, Engine.Engine>([
      [space, engine],
      [foreign, foreignEngine],
    ]);

    const homeDoc = runtime.getCell<{ value: number }>(
      space,
      "wave-xspace-home",
      undefined,
    );
    const foreignSeed = runtime.getCell<{ value: number }>(
      foreign,
      "wave-xspace-foreign-seed",
      undefined,
    );
    const foreignOut = runtime.getCell<{ value: number }>(
      foreign,
      "wave-xspace-foreign-out",
      undefined,
    );
    const homeOut = runtime.getCell<{ value: number }>(
      space,
      "wave-xspace-home-out",
      undefined,
    );

    const wave = newWave({ lease });
    runtime.installSealDestination(wave);

    // The writer: a provisioning handler seals a FOREIGN write plus a
    // home write a rival will race (whole-doc set → semantic conflict →
    // requeue in the first resolve pass).
    const writerTx = runtime.edit();
    stampWaveRunContext(writerTx, {
      actionId: "provision-writer",
      kind: "event-handler",
      eventId: "e-foreign-writer",
      acting: { user: "did:key:alice", session: "sess-1" },
      // The §2b provisioning carriage (Phase 5's accept gate).
      capabilityRef: "cap:test-grant",
    });
    writerTx.enableMultiSpaceWrites?.([foreign, space]);
    foreignSeed.withTx(writerTx).set({ value: 3 });
    homeDoc.withTx(writerTx).set({ value: 1 });
    expect((await writerTx.commit().settled).error).toBeUndefined();

    // The reader: reads the writer's FOREIGN sealed write through the
    // foreign replica's layered view and derives writes in both spaces.
    const readerTx = runtime.edit();
    stampWaveRunContext(readerTx, {
      actionId: "derive-from-foreign",
      kind: "derivation",
      // A demanded run acting as its demander (the Phase-5 wish shape:
      // per-demanding-identity resolution riding §2b's crossing) — the
      // acting + grant carriage is what admits its foreign write at
      // the accept gate.
      acting: { user: "did:key:alice", session: "sess-1" },
      scopeKeyIdentity: { principal: "did:key:alice", sessionId: "sess-1" },
      capabilityRef: "cap:test-grant",
    });
    readerTx.enableMultiSpaceWrites?.([foreign, space]);
    const seen = foreignSeed.withTx(readerTx).get();
    expect(seen).toEqual({ value: 3 });
    foreignOut.withTx(readerTx).set({ value: seen!.value + 1 });
    homeOut.withTx(readerTx).set({ value: seen!.value + 10 });
    expect((await readerTx.commit().settled).error).toBeUndefined();
    runtime.clearSealDestination();

    const homeLink = homeDoc.getAsNormalizedFullLink();
    Engine.applyCommit(engine, {
      sessionId: "rival-session",
      principal: "user:rival",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: homeLink.id,
          value: { value: { value: 1000 } },
        }],
      },
    });

    const sink = new EngineWaveCommitSink({
      engineFor: (s) => engines.get(s)!,
      sessionId: "wave-test-service",
    });
    const outcome = await wave.commitWave(sink);
    await wave.settled();

    // The writer requeued, so its foreign write never lands — and the
    // reader derived from it, so NOTHING the reader wrote may commit,
    // in EITHER space (§3d: no blind derived writes). The foreign read
    // rides the reader's foreign sealed commit, which is what the
    // per-space closure resolves it against.
    expect(outcome.aborted).toBeUndefined();
    expect(outcome.requeuedEventIds).toEqual(["e-foreign-writer"]);
    expect(outcome.dispositions).toEqual([
      { kind: "requeued" },
      { kind: "dropped" },
    ]);
    expect(outcome.dependencyDroppedWrites).toBe(1);
    const foreignOutLink = foreignOut.getAsNormalizedFullLink();
    expect(
      Engine.selectDocHead(foreignEngine, {
        id: foreignOutLink.id,
        scopeKey: "space",
      }),
    ).toBe(0);
    const homeOutLink = homeOut.getAsNormalizedFullLink();
    expect(
      Engine.selectDocHead(engine, { id: homeOutLink.id, scopeKey: "space" }),
    ).toBe(0);
  });

  it("disposes each contribution's writes to a conflicted doc independently: one handler's rebase never absolves a derivation's superseded write", async () => {
    const lease = await liveLease();

    const doc = runtime.getCell<{ a: number; b: number }>(
      space,
      "wave-mixed",
      undefined,
    );
    const input = runtime.getCell<{ value: number }>(
      space,
      "wave-mixed-input",
      undefined,
    );
    const seedTx = runtime.edit();
    doc.withTx(seedTx).set({ a: 1, b: 1 });
    input.withTx(seedTx).set({ value: 5 });
    expect((await seedTx.commit().settled).error).toBeUndefined();
    const inputSeq = Engine.serverSeq(engine);

    const wave = newWave({ lease });
    runtime.installSealDestination(wave);

    // A handler patches /value/a — disjoint from the rival, so it
    // legitimately rebases.
    const handlerTx = runtime.edit();
    stampWaveRunContext(handlerTx, {
      actionId: "handle-a",
      kind: "event-handler",
      eventId: "e-mixed",
      acting: { user: "did:key:alice" },
    });
    doc.withTx(handlerTx).key("a").set(2);
    expect((await handlerTx.commit().settled).error).toBeUndefined();

    // A pure derivation READS an input and whole-doc-sets the SAME doc:
    // its write must be judged on its own — superseded, dropped — not
    // ride the handler's rebase.
    const derivationTx = runtime.edit();
    stampWaveRunContext(derivationTx, {
      actionId: "derive-mixed",
      kind: "derivation",
    });
    const seen = input.withTx(derivationTx).get();
    doc.withTx(derivationTx).set({ a: seen!.value, b: seen!.value });
    expect((await derivationTx.commit().settled).error).toBeUndefined();
    runtime.clearSealDestination();

    const link = doc.getAsNormalizedFullLink();
    Engine.applyCommit(engine, {
      sessionId: "rival-session",
      principal: "user:rival",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "patch",
          id: link.id,
          patches: [{ op: "replace", path: "/value/b", value: 50 }],
        }],
      },
    });

    const outcome = await wave.commitWave(newSink());
    await wave.settled();

    expect(outcome.aborted).toBeUndefined();
    expect(outcome.committedEventIds).toEqual(["e-mixed"]);
    expect(outcome.supersededWrites).toBe(1);
    expect(outcome.dispositions[1]).toEqual({ kind: "dropped" });
    // The authored b survives and the rebased a lands; the stale
    // derivation clobbered nothing.
    const stored = Engine.readState(engine, { id: link.id });
    expect(stored?.document).toEqual({ value: { a: 2, b: 50 } });
    // The Q1 corollary (§3d, RULED 2026-08-05): the dropped-write
    // SURVIVOR still lands its basis rows — its reads are true, and no
    // recompute-owed mark exists.
    const derivationBasis = selectSchedulerBasisRows(engine, {
      branch: "",
      action: "derive-mixed",
      actionScopeKey: "space",
    });
    const inputLink = input.getAsNormalizedFullLink();
    expect(derivationBasis.find((row) => row.entity === inputLink.id))
      .toEqual({
        entitySpace: space,
        entity: inputLink.id,
        entityScopeKey: "space",
        seq: inputSeq,
      });
  });

  it("requeues a second handler whose patch overlaps the concurrent write, while the first handler's disjoint patch rebases", async () => {
    const lease = await liveLease();

    const doc = runtime.getCell<{ a: number; b: number }>(
      space,
      "wave-two-handlers",
      undefined,
    );
    const seedTx = runtime.edit();
    doc.withTx(seedTx).set({ a: 1, b: 1 });
    expect((await seedTx.commit().settled).error).toBeUndefined();

    const wave = newWave({ lease });
    runtime.installSealDestination(wave);

    const firstTx = runtime.edit();
    stampWaveRunContext(firstTx, {
      actionId: "handle-a",
      kind: "event-handler",
      eventId: "e-first",
      acting: { user: "did:key:alice" },
    });
    doc.withTx(firstTx).key("a").set(2);
    expect((await firstTx.commit().settled).error).toBeUndefined();

    // The second handler patches /value/b — the SAME field the rival
    // writes — so its rebase conflicts semantically and it requeues.
    const secondTx = runtime.edit();
    stampWaveRunContext(secondTx, {
      actionId: "handle-b",
      kind: "event-handler",
      eventId: "e-second",
      acting: { user: "did:key:bob" },
    });
    doc.withTx(secondTx).key("b").set(7);
    expect((await secondTx.commit().settled).error).toBeUndefined();
    runtime.clearSealDestination();

    const link = doc.getAsNormalizedFullLink();
    Engine.applyCommit(engine, {
      sessionId: "rival-session",
      principal: "user:rival",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "patch",
          id: link.id,
          patches: [{ op: "replace", path: "/value/b", value: 50 }],
        }],
      },
    });

    const outcome = await wave.commitWave(newSink());
    await wave.settled();

    expect(outcome.aborted).toBeUndefined();
    expect(outcome.committedEventIds).toEqual(["e-first"]);
    expect(outcome.requeuedEventIds).toEqual(["e-second"]);
    // The rival's b stands; the raced consequence did not commit blind.
    const stored = Engine.readState(engine, { id: link.id });
    expect(stored?.document).toEqual({ value: { a: 2, b: 50 } });
  });

  /** C8d scenario: a requeued parent event with a same-wave cascade
   * child. The parent's whole-doc set races a rival (semantic conflict →
   * requeue); the child writes its own doc and reads NOTHING of the
   * parent's, so only the cascade closure ties their fates. */
  const runCascadeRequeueScenario = async () => {
    const lease = await liveLease();
    const parentDoc = runtime.getCell<{ value: number }>(
      space,
      "wave-cascade-parent",
      undefined,
    );
    const childDoc = runtime.getCell<{ value: number }>(
      space,
      "wave-cascade-child",
      undefined,
    );

    const wave = newWave({ lease });
    runtime.installSealDestination(wave);

    const parentTx = runtime.edit();
    stampWaveRunContext(parentTx, {
      actionId: "handle-cascade-parent",
      kind: "event-handler",
      eventId: "e-parent",
      acting: { user: "did:key:alice" },
    });
    parentDoc.withTx(parentTx).set({ value: 1 });
    expect((await parentTx.commit().settled).error).toBeUndefined();

    const childTx = runtime.edit();
    stampWaveRunContext(childTx, {
      actionId: "handle-cascade-child",
      kind: "event-handler",
      eventId: "e-child",
      parentEventId: "e-parent",
      acting: { user: "did:key:alice" },
    });
    childDoc.withTx(childTx).set({ value: 2 });
    expect((await childTx.commit().settled).error).toBeUndefined();
    runtime.clearSealDestination();

    const parentLink = parentDoc.getAsNormalizedFullLink();
    Engine.applyCommit(engine, {
      sessionId: "rival-session",
      principal: "user:rival",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: parentLink.id,
          value: { value: { value: 1000 } },
        }],
      },
    });

    const outcome = await wave.commitWave(newSink());
    await wave.settled();
    return { outcome, childDoc };
  };

  it("folds a same-wave cascade child into its requeued parent's rollback (C8d closure)", async () => {
    const { outcome, childDoc } = await runCascadeRequeueScenario();

    // The child raced nothing itself — only the cascade closure rolls it
    // back with its parent. Its write must not land: the parent's re-run
    // re-mints the cascade, and a committed child would double it.
    expect(outcome.aborted).toBeUndefined();
    expect(outcome.dispositions).toEqual([
      { kind: "requeued" },
      { kind: "requeued" },
    ]);
    expect(outcome.committedEventIds).toEqual([]);
    expect(outcome.seq).toBeUndefined();
    const childLink = childDoc.getAsNormalizedFullLink();
    expect(
      Engine.selectDocHead(engine, { id: childLink.id, scopeKey: "space" }),
    ).toBe(0);
  });

  it("reports SURVIVING requeues only: a cascade child of a requeued parent has no durable entry to retry", async () => {
    const { outcome } = await runCascadeRequeueScenario();

    // The child rolled back WITH its parent (previous test), but the
    // serving loop must be told to retry only the PARENT: the cascade
    // child never got a durable stream entry — the parent's re-run
    // re-mints it with a fresh id — so reporting it would make the loop
    // retry an event that does not exist.
    expect(outcome.requeuedEventIds).toEqual(["e-parent"]);
  });

  it("the emit-path tail read is append mechanics, not a dependency (review 2026-08-11 M3, RULED let-stand 2026-08-13): a derivation emitter neither logs nor bases on the target sidecar", async () => {
    // LT6's case: a demanded DERIVATION that emits. Pre-fix, cell.ts's
    // LT1 emission read the sidecar tail UNMARKED, so the emitting
    // run's dependency log and basis rows contained the target stream
    // doc — a neighbor's append to the same stream RE-RAN the emitter
    // (which re-emitted under a fresh eventId). The adjudication: a
    // sender does not re-send because someone else sent — the read is
    // append mechanics, classified with the machinery-read boundary
    // (`ignoreReadForScheduling` + `mergeableOpRead`, the Cell.push
    // precedent).
    const lease = await liveLease();
    const servingManager = EmulatedStorageManager.connectTo(server, {
      as: signer,
    });
    const servingRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: servingManager,
      servingPosture: true,
      experimental: { serverExecution: true },
    });
    try {
      const streamCell = servingRuntime.getCell<unknown>(
        space,
        "m3-emitter-stream",
        { asCell: ["stream"] },
      );
      const seed = servingRuntime.getCell<{ value: number }>(
        space,
        "m3-emitter-seed",
        undefined,
      );
      {
        const tx = servingRuntime.edit();
        seed.withTx(tx).set({ value: 7 });
        expect((await tx.commit().settled).error).toBeUndefined();
      }
      const seedSeq = Engine.serverSeq(engine);

      const wave = new WaveAccumulator({
        space,
        basisSeq: Engine.serverSeq(engine),
        scopeKeyIdentity: {
          principal: signer.did(),
          sessionId: "m3-session",
        },
        replicaFor: (s) => servingManager.open(s).replica,
        lease,
      });
      servingRuntime.installSealDestination(wave);

      // The demanded-derivation emitter: reads the seed (its one
      // genuine dependency), then emits on the stream — the LT1
      // same-space carriage writes the sidecar entry into this tx.
      const emitTx = servingRuntime.edit();
      stampWaveRunContext(emitTx, {
        actionId: "m3-emitter",
        kind: "derivation",
      });
      const base = seed.withTx(emitTx).get();
      expect(base?.value).toBe(7);
      streamCell.withTx(emitTx).send({ ping: 1 } as never);

      const streamLink = streamCell.getAsNormalizedFullLink();
      const sidecarId = streamEntriesDocId({
        id: streamLink.id,
        path: [...streamLink.path],
      });
      const seedId = seed.getAsNormalizedFullLink().id;

      // The DEPENDENCY-LOG half (the no-re-run mechanism: the
      // scheduler subscribes the action to exactly these reads): the
      // sidecar must NOT be among them; the seed must be.
      const log = txToReactivityLog(emitTx);
      expect(log.reads.some((read) => read.id === seedId)).toBe(true);
      expect(
        log.reads.concat(log.shallowReads).some((read) =>
          read.id === sidecarId
        ),
      ).toBe(false);
      // The WRITE stays logged — the emitter genuinely wrote the entry.
      expect(log.writes.some((write) => write.id === sidecarId)).toBe(true);

      expect((await emitTx.commit().settled).error).toBeUndefined();
      servingRuntime.clearSealDestination();
      const outcome = await wave.commitWave(newSink());
      await wave.settled();
      expect(outcome.aborted).toBeUndefined();
      expect(outcome.seq).toBeDefined();

      // The BASIS-ROW half (§3b): the emitter's rows carry the seed —
      // and never the sidecar (pre-fix the tail read put it there, so
      // a restart-time basis check re-coupled emitter to stream too).
      const rows = selectSchedulerBasisRows(engine, {
        branch: "",
        action: "m3-emitter",
        actionScopeKey: "space",
      });
      expect(rows.some((row) => row.entity === seedId)).toBe(true);
      expect(rows.some((row) => row.entity === sidecarId)).toBe(false);
      const seedRow = rows.find((row) => row.entity === seedId);
      expect(seedRow?.seq).toBe(seedSeq);

      // Sanity: the emission itself LANDED (the exclusion removed the
      // dependency, not the append) — stamped seq, inherited actor.
      const sidecar = Engine.readState(engine, { id: sidecarId })?.document
        ?.value as
          | {
            entries?: Array<
              { seq?: number; firedAt?: { session?: string } }
            >;
          }
          | undefined;
      expect(sidecar?.entries?.length).toBe(1);
      expect(typeof sidecar?.entries?.[0].seq).toBe("number");
      expect(sidecar?.entries?.[0].firedAt?.session).toBe("server");
    } finally {
      await lease.release();
      await servingRuntime.dispose();
      await servingManager.close();
    }
  });

  it("a symbol-bearing FabricValue payload survives wave assembly and stamping — the spine clones never re-encode payloads (verdict blocker, 2026-08-12)", async () => {
    // Registry-interned symbols are valid FabricValues
    // (data-model/interface.ts). Pre-fix, BOTH the batch build
    // (wave.ts) and the engine's stamping helper (engine.ts) ran
    // `structuredClone` over the whole sidecar op: a valid symbol
    // payload threw `DataCloneError` mid-assembly and the
    // event-and-consequence commit aborted.
    const lease = await liveLease();
    const servingManager = EmulatedStorageManager.connectTo(server, {
      as: signer,
    });
    const servingRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: servingManager,
      servingPosture: true,
      experimental: { serverExecution: true },
    });
    try {
      const streamCell = servingRuntime.getCell<unknown>(
        space,
        "symbol-payload-stream",
        { asCell: ["stream"] },
      );
      const wave = new WaveAccumulator({
        space,
        basisSeq: Engine.serverSeq(engine),
        scopeKeyIdentity: {
          principal: signer.did(),
          sessionId: "symbol-session",
        },
        replicaFor: (s) => servingManager.open(s).replica,
        lease,
      });
      servingRuntime.installSealDestination(wave);
      const emitTx = servingRuntime.edit();
      stampWaveRunContext(emitTx, {
        actionId: "symbol-emitter",
        kind: "derivation",
      });
      streamCell.withTx(emitTx).send(
        { tag: Symbol.for("cf:test-tag") } as never,
      );
      expect((await emitTx.commit().settled).error).toBeUndefined();
      servingRuntime.clearSealDestination();
      const outcome = await wave.commitWave(newSink());
      await wave.settled();
      // Pre-fix: DataCloneError aborted the wave right here.
      expect(outcome.aborted).toBeUndefined();
      expect(outcome.seq).toBeDefined();
      const streamLink = streamCell.getAsNormalizedFullLink();
      const sidecarId = streamEntriesDocId({
        id: streamLink.id,
        path: [...streamLink.path],
      });
      const sidecar = Engine.readState(engine, { id: sidecarId })?.document
        ?.value as
          | { entries?: Array<{ seq?: number }> }
          | undefined;
      expect(sidecar?.entries?.length).toBe(1);
      expect(typeof sidecar?.entries?.[0].seq).toBe("number");
    } finally {
      await lease.release();
      await servingRuntime.dispose();
      await servingManager.close();
    }
  });

  it("drops a derivation that read a requeued handler's sealed write (nothing derived from withdrawn state commits)", async () => {
    const lease = await liveLease();
    const consequence = runtime.getCell<{ value: number }>(
      space,
      "wave-requeued-consequence",
      undefined,
    );
    const derived = runtime.getCell<{ value: number }>(
      space,
      "wave-derived-from-requeued",
      undefined,
    );

    const wave = newWave({ lease });
    runtime.installSealDestination(wave);

    const handlerTx = runtime.edit();
    stampWaveRunContext(handlerTx, {
      actionId: "handle-withdrawn",
      kind: "event-handler",
      eventId: "e-withdrawn",
      acting: { user: "did:key:alice" },
    });
    consequence.withTx(handlerTx).set({ value: 5 });
    expect((await handlerTx.commit().settled).error).toBeUndefined();

    // The derivation READS the handler's sealed write through the
    // layered view, then writes its own doc.
    const deriveTx = runtime.edit();
    stampWaveRunContext(deriveTx, {
      actionId: "derive-from-withdrawn",
      kind: "derivation",
    });
    const seen = consequence.withTx(deriveTx).get();
    expect(seen).toEqual({ value: 5 });
    derived.withTx(deriveTx).set({ value: seen!.value + 1 });
    expect((await deriveTx.commit().settled).error).toBeUndefined();
    runtime.clearSealDestination();

    // A rival whole-doc set races the consequence: semantic conflict, so
    // the handler REQUEUES (not a per-doc drop — the closure must fold
    // the reader in off the requeue arm specifically).
    const link = consequence.getAsNormalizedFullLink();
    Engine.applyCommit(engine, {
      sessionId: "rival-session",
      principal: "user:rival",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: link.id,
          value: { value: { value: 1000 } },
        }],
      },
    });

    const outcome = await wave.commitWave(newSink());
    await wave.settled();

    // The derivation derived from state that will re-run later:
    // committing it would be §3d's forbidden blind derived write.
    expect(outcome.aborted).toBeUndefined();
    expect(outcome.requeuedEventIds).toEqual(["e-withdrawn"]);
    expect(outcome.dispositions).toEqual([
      { kind: "requeued" },
      { kind: "dropped" },
    ]);
    expect(outcome.dependencyDroppedWrites).toBe(1);
    const derivedLink = derived.getAsNormalizedFullLink();
    expect(
      Engine.selectDocHead(engine, { id: derivedLink.id, scopeKey: "space" }),
    ).toBe(0);
  });

  it("re-resolves when the sink's in-transaction re-verification names a doc that moved after the head query", async () => {
    const lease = await liveLease();
    const wave = newWave({ lease });
    runtime.installSealDestination(wave);

    const x = runtime.getCell<{ value: number }>(space, "wave-race", undefined);
    const keep = runtime.getCell<{ value: number }>(
      space,
      "wave-race-keep",
      undefined,
    );
    const tx = runtime.edit();
    stampWaveRunContext(tx, { actionId: "derive-race", kind: "derivation" });
    x.withTx(tx).set({ value: 1 });
    keep.withTx(tx).set({ value: 2 });
    expect((await tx.commit().settled).error).toBeUndefined();
    const settlement = waveSettlementOf(tx);
    expect(settlement).toBeDefined();
    runtime.clearSealDestination();

    // The rival lands BETWEEN the accumulator's head query and the store
    // transaction: injected on the sink's first home commit attempt, so
    // only the engine's in-transaction re-verification can catch it.
    const xLink = x.getAsNormalizedFullLink();
    const inner = newSink();
    let homeAttempts = 0;
    const racingSink: WaveCommitSink = {
      currentHeads: (s, docs) => inner.currentHeads(s, docs),
      concurrentWritePaths: (s, doc, since) =>
        inner.concurrentWritePaths(s, doc, since),
      commitWave: (batch) => {
        homeAttempts += 1;
        if (homeAttempts === 1) {
          Engine.applyCommit(engine, {
            sessionId: "rival-session",
            principal: "user:rival",
            commit: {
              localSeq: 1,
              reads: { confirmed: [], pending: [] },
              operations: [{
                op: "set",
                id: xLink.id,
                value: { value: { value: 99 } },
              }],
            },
          });
        }
        return inner.commitWave(batch);
      },
    };

    const outcome = await wave.commitWave(racingSink);
    await wave.settled();
    const settled = await settlement!;

    // Attempt 1 was rejected with the doc NAMED; the loop folded it in,
    // dropped the superseded write, and attempt 2 committed the rest.
    expect(homeAttempts).toBe(2);
    expect(outcome.aborted).toBeUndefined();
    expect(outcome.supersededWrites).toBe(1);
    expect(outcome.dispositions[0]).toEqual({
      kind: "partially-dropped",
      droppedOps: 1,
    });
    // The derivation's other write committed, so its settlement succeeds,
    // naming the document it lost.
    expect(settled.error).toBeUndefined();
    expect(settled.ok?.supersededOutputs?.map(({ id }) => id)).toEqual([
      xLink.id,
    ]);
    const stored = Engine.readState(engine, { id: xLink.id });
    expect(stored?.document).toEqual({ value: { value: 99 } });
    const keepLink = keep.getAsNormalizedFullLink();
    expect(
      Engine.selectDocHead(engine, { id: keepLink.id, scopeKey: "space" }),
    ).toBe(outcome.seq);
    await runtime.idle();
    expect(keep.get()).toEqual({ value: 2 });
  });

  it("resolves a sink-reported precondition failure per owning contribution, never whole-wave", async () => {
    const lease = await liveLease();
    const guarded = runtime.getCell<{ value: number }>(
      space,
      "wave-guarded-out",
      undefined,
    );
    const independent = runtime.getCell<{ value: number }>(
      space,
      "wave-independent-out",
      undefined,
    );

    // The doc the handler's create-only gate targets, created by a rival
    // DIRECTLY against the engine: the replica never sees it, so only
    // the engine's in-transaction validation can catch the violation —
    // exactly the race the wave-side resolution loop exists for.
    const takenId = "of:wave-precondition-taken";
    Engine.applyCommit(engine, {
      sessionId: "rival-session",
      principal: "user:rival",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: takenId,
          value: { value: { value: 1 } },
        }],
      },
    });

    const wave = newWave({ lease });
    runtime.installSealDestination(wave);

    const handlerTx = runtime.edit();
    stampWaveRunContext(handlerTx, {
      actionId: "handle-guarded",
      kind: "event-handler",
      eventId: "e-guarded",
      acting: { user: "did:key:alice" },
    });
    guarded.withTx(handlerTx).set({ value: 1 });
    // Non-null assert rather than `?.`: a silently skipped gate would
    // make this test vacuous — absence must throw.
    handlerTx.addCommitPrecondition!(space, {
      kind: "entity-absent",
      id: takenId,
    });
    expect((await handlerTx.commit().settled).error).toBeUndefined();

    const deriveTx = runtime.edit();
    stampWaveRunContext(deriveTx, {
      actionId: "derive-independent",
      kind: "derivation",
    });
    independent.withTx(deriveTx).set({ value: 2 });
    expect((await deriveTx.commit().settled).error).toBeUndefined();
    runtime.clearSealDestination();

    const outcome = await wave.commitWave(newSink());
    await wave.settled();

    // Per-owning-contribution resolution: the handler REQUEUES on its
    // violated gate, the unrelated derivation COMMITS. A whole-wave
    // abort here would be §3d's forbidden whole-wave CAS failure shape.
    expect(outcome.aborted).toBeUndefined();
    expect(outcome.dispositions).toEqual([
      { kind: "requeued" },
      { kind: "committed" },
    ]);
    expect(outcome.requeuedEventIds).toEqual(["e-guarded"]);
    expect(outcome.committedEventIds).toEqual([]);
    const guardedLink = guarded.getAsNormalizedFullLink();
    expect(
      Engine.selectDocHead(engine, { id: guardedLink.id, scopeKey: "space" }),
    ).toBe(0);
    const independentLink = independent.getAsNormalizedFullLink();
    expect(
      Engine.selectDocHead(engine, {
        id: independentLink.id,
        scopeKey: "space",
      }),
    ).toBe(outcome.seq);
  });

  it("resolves a failed value pin per owning contribution, never whole-wave", async () => {
    const lease = await liveLease();
    const guarded = runtime.getCell<{ value: number }>(
      space,
      "wave-pinned-out",
      undefined,
    );
    const independent = runtime.getCell<{ value: number }>(
      space,
      "wave-pin-independent-out",
      undefined,
    );

    // The document the handler pinned holds a value other than the one the
    // pin was taken over, as it does after a rival's commit lands between
    // the run and the wave's commit. Written DIRECTLY against the engine, so
    // only the engine's in-transaction validation sees it.
    const pinnedId = "of:wave-pinned-moved";
    Engine.applyCommit(engine, {
      sessionId: "rival-session",
      principal: "user:rival",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: pinnedId,
          value: { value: { value: 2 } },
        }],
      },
    });

    const wave = newWave({ lease });
    runtime.installSealDestination(wave);

    const handlerTx = runtime.edit();
    stampWaveRunContext(handlerTx, {
      actionId: "handle-pinned",
      kind: "event-handler",
      eventId: "e-pinned",
      acting: { user: "did:key:alice" },
    });
    guarded.withTx(handlerTx).set({ value: 1 });
    // Non-null assert rather than `?.`: a silently skipped pin would make
    // this test vacuous.
    handlerTx.addCommitPrecondition!(space, {
      kind: "entity-value-hash",
      id: pinnedId,
      valueHash: commitPreconditionValueHash({ value: 1 }),
    });
    expect((await handlerTx.commit().settled).error).toBeUndefined();

    const deriveTx = runtime.edit();
    stampWaveRunContext(deriveTx, {
      actionId: "derive-pin-independent",
      kind: "derivation",
    });
    independent.withTx(deriveTx).set({ value: 2 });
    expect((await deriveTx.commit().settled).error).toBeUndefined();
    runtime.clearSealDestination();

    const outcome = await wave.commitWave(newSink());
    await wave.settled();

    // The handler REQUEUES on its failed pin; the unrelated derivation
    // COMMITS in the same wave.
    expect(outcome.aborted).toBeUndefined();
    expect(outcome.dispositions).toEqual([
      { kind: "requeued" },
      { kind: "committed" },
    ]);
    expect(outcome.requeuedEventIds).toEqual(["e-pinned"]);
    const guardedLink = guarded.getAsNormalizedFullLink();
    expect(
      Engine.selectDocHead(engine, { id: guardedLink.id, scopeKey: "space" }),
    ).toBe(0);
    const independentLink = independent.getAsNormalizedFullLink();
    expect(
      Engine.selectDocHead(engine, {
        id: independentLink.id,
        scopeKey: "space",
      }),
    ).toBe(outcome.seq);
  });

  it("validates a preconditions-only wave instead of short-circuiting (a violated gate must not resolve committed)", async () => {
    const lease = await liveLease();
    const takenId = "of:wave-preconditions-only-taken";
    Engine.applyCommit(engine, {
      sessionId: "rival-session",
      principal: "user:rival",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: takenId,
          value: { value: { value: 1 } },
        }],
      },
    });

    const wave = newWave({ lease });
    runtime.installSealDestination(wave);
    const guardTx = runtime.edit();
    stampWaveRunContext(guardTx, {
      actionId: "derive-guard",
      kind: "derivation",
    });
    guardTx.addCommitPrecondition!(space, {
      kind: "entity-absent",
      id: takenId,
    });
    expect((await guardTx.commit().settled).error).toBeUndefined();
    runtime.clearSealDestination();
    expect(wave.contributionCount).toBe(1);

    const seqBefore = Engine.serverSeq(engine);
    const outcome = await wave.commitWave(newSink());
    await wave.settled();

    // A home batch with 0 ops and 0 consequenceOf but a NON-EMPTY gate
    // must reach the sink: short-circuiting it resolves the contribution
    // committed (seq 0) with the gate never validated.
    expect(outcome.dispositions).toEqual([{ kind: "dropped" }]);
    expect(outcome.seq).toBeUndefined();
    expect(Engine.serverSeq(engine)).toBe(seqBefore);
  });

  it("attaches the explicit scope_key on a scoped write at seal time, and the engine keys the row by it", async () => {
    const lease = await liveLease();
    const wave = newWave({ lease });
    runtime.installSealDestination(wave);

    const scoped = runtime.getCell<{ value: number }>(
      space,
      "wave-scoped",
      undefined,
      undefined,
      "user",
    );
    const tx = runtime.edit();
    stampWaveRunContext(tx, {
      actionId: "handle-scoped",
      kind: "event-handler",
      eventId: "e-scoped",
      acting: { user: "did:key:alice", session: "sess-1" },
    });
    scoped.withTx(tx).set({ value: 1 });
    expect((await tx.commit().settled).error).toBeUndefined();
    runtime.clearSealDestination();

    const outcome = await wave.commitWave(newSink());
    await wave.settled();
    expect(outcome.aborted).toBeUndefined();

    const expectedKey = Engine.resolveScopeKey("user", {
      principal: signer.did(),
      sessionId: "wave-test-session",
    });
    const row = engine.database.prepare(
      `SELECT annotations FROM "commit" WHERE seq = :seq`,
    ).get({ seq: outcome.seq }) as { annotations: string };
    const annotations = decodeMemoryBoundary(row.annotations) as Array<
      Record<string, unknown>
    >;
    const scopedAnnotation = annotations.find((a) => a.scopeKey !== undefined);
    expect(scopedAnnotation?.scopeKey).toBe(expectedKey);
    expect(scopedAnnotation?.actingUser).toBe("did:key:alice");
    const link = scoped.getAsNormalizedFullLink();
    const revision = engine.database.prepare(
      `SELECT scope_key FROM revision WHERE id = :id`,
    ).get({ id: link.id }) as { scope_key: string };
    expect(revision.scope_key).toBe(expectedKey);
  });

  it("replaces a same-instance action's basis rows with the LAST run's set within one wave", async () => {
    const lease = await liveLease();

    const seedA = runtime.getCell<{ value: number }>(
      space,
      "wave-seed-a",
      undefined,
    );
    const seedB = runtime.getCell<{ value: number }>(
      space,
      "wave-seed-b",
      undefined,
    );
    const outA = runtime.getCell<{ value: number }>(
      space,
      "wave-out-a",
      undefined,
    );
    const outB = runtime.getCell<{ value: number }>(
      space,
      "wave-out-b",
      undefined,
    );
    for (const [cell, value] of [[seedA, 1], [seedB, 2]] as const) {
      const tx = runtime.edit();
      cell.withTx(tx).set({ value });
      expect((await tx.commit().settled).error).toBeUndefined();
    }

    const wave = newWave({ lease });
    runtime.installSealDestination(wave);
    // The same action instance runs twice in one wave (re-dirtied by a
    // later input); §3b's overwrite unit: the LAST run's rows replace
    // the first run's as a set — never a union.
    const run1 = runtime.edit();
    stampWaveRunContext(run1, { actionId: "recompute", kind: "derivation" });
    outA.withTx(run1).set({ value: seedA.withTx(run1).get()!.value + 1 });
    expect((await run1.commit().settled).error).toBeUndefined();
    const run2 = runtime.edit();
    stampWaveRunContext(run2, { actionId: "recompute", kind: "derivation" });
    outB.withTx(run2).set({ value: seedB.withTx(run2).get()!.value + 1 });
    expect((await run2.commit().settled).error).toBeUndefined();
    runtime.clearSealDestination();

    const outcome = await wave.commitWave(newSink());
    await wave.settled();
    expect(outcome.aborted).toBeUndefined();

    const basis = selectSchedulerBasisRows(engine, {
      branch: "",
      action: "recompute",
      actionScopeKey: "space",
    });
    const entities = basis.map((row) => row.entity);
    const seedALink = seedA.getAsNormalizedFullLink();
    const seedBLink = seedB.getAsNormalizedFullLink();
    expect(entities).toContain(seedBLink.id);
    expect(entities).not.toContain(seedALink.id);
  });

  it("isolates a failed seal to its own action (an aborted tx discards only its own writes)", async () => {
    const lease = await liveLease();
    const wave = newWave({ lease });
    runtime.installSealDestination(wave);

    const kept = runtime.getCell<{ value: number }>(
      space,
      "wave-kept",
      undefined,
    );
    const tx1 = runtime.edit();
    stampWaveRunContext(tx1, { actionId: "derive-kept", kind: "derivation" });
    kept.withTx(tx1).set({ value: 1 });
    expect((await tx1.commit().settled).error).toBeUndefined();

    // The second action aborts before commit: it never reaches the wave.
    const dropped = runtime.getCell<{ value: number }>(
      space,
      "wave-aborted",
      undefined,
    );
    const tx2 = runtime.edit();
    stampWaveRunContext(tx2, { actionId: "derive-drop", kind: "derivation" });
    dropped.withTx(tx2).set({ value: 2 });
    tx2.abort("test");

    expect(wave.contributionCount).toBe(1);
    runtime.clearSealDestination();
    const outcome = await wave.commitWave(newSink());
    await wave.settled();
    expect(outcome.dispositions).toEqual([{ kind: "committed" }]);
    const keptLink = kept.getAsNormalizedFullLink();
    const droppedLink = dropped.getAsNormalizedFullLink();
    expect(
      Engine.selectDocHead(engine, { id: keptLink.id, scopeKey: "space" }),
    ).toBe(outcome.seq);
    expect(
      Engine.selectDocHead(engine, { id: droppedLink.id, scopeKey: "space" }),
    ).toBe(0);
  });

  it("stage F: delegated foreign scoped writes key from the CARRIED acting identity; missing or partial carriage is refused (protocol.md §2's delegated row)", async () => {
    const foreignSigner = await Identity.fromPassphrase(
      "wave delegated foreign space",
    );
    const foreign = foreignSigner.did() as MemorySpace;
    const foreignEngine = await server.engineForSpace(foreign);
    seedGenesisAcl(foreignEngine, foreign);
    const lease = await liveLease();
    const engines = new Map<MemorySpace, Engine.Engine>([
      [space, engine],
      [foreign, foreignEngine],
    ]);

    const provision = async (
      context: Parameters<typeof stampWaveRunContext>[1],
      value: number,
    ): Promise<WaveAccumulator> => {
      const wave = newWave({ lease });
      runtime.installSealDestination(wave);
      const foreignScoped = runtime.getCell<{ value: number }>(
        foreign,
        "wave-delegated-scoped",
        undefined,
        undefined,
        "user",
      );
      const home = runtime.getCell<{ value: number }>(
        space,
        "wave-delegated-home",
        undefined,
      );
      const tx = runtime.edit();
      stampWaveRunContext(tx, context);
      tx.enableMultiSpaceWrites?.([foreign, space]);
      foreignScoped.withTx(tx).set({ value });
      home.withTx(tx).set({ value: value + 1 });
      expect((await tx.commit().settled).error).toBeUndefined();
      runtime.clearSealDestination();
      return wave;
    };

    // WITH full delegated carriage: admitted; the foreign scoped row is
    // keyed by the ACTING principal's instance — never the sink's own.
    const acting = { user: "did:key:alice", session: "sess-1" };
    const okWave = await provision({
      actionId: "provision-scoped",
      kind: "event-handler",
      eventId: "e-delegated",
      acting,
      scopeKeyIdentity: { principal: acting.user, sessionId: acting.session },
      capabilityRef: "cap:test-grant",
    }, 7);
    const sink = new EngineWaveCommitSink({
      engineFor: (s) => engines.get(s)!,
      sessionId: executionLeaseHolder(`service:${space}`),
    });
    const outcome = await okWave.commitWave(sink);
    await okWave.settled();
    expect(outcome.aborted).toBeUndefined();

    const foreignRows = foreignEngine.database.prepare(
      `SELECT scope_key FROM revision WHERE id = :id`,
    ).all({
      id: runtime.getCell<{ value: number }>(
        foreign,
        "wave-delegated-scoped",
        undefined,
        undefined,
        "user",
      ).getAsNormalizedFullLink().id,
    }) as { scope_key: string }[];
    expect(foreignRows.map((r) => r.scope_key)).toEqual([
      "user:did%3Akey%3Aalice",
    ]);
    const meta = foreignEngine.database.prepare(
      `SELECT class, acting_principal, acting_session, capability_ref
       FROM "commit" ORDER BY seq DESC LIMIT 1`,
    ).get() as Record<string, string>;
    expect(meta.class).toBe("authored");
    expect(meta.acting_principal).toBe("did:key:alice");
    expect(meta.acting_session).toBe("sess-1");
    expect(meta.capability_ref).toBe("cap:test-grant");

    // WITHOUT the capabilityRef (partial carriage): refused at
    // ACCUMULATION (Phase 5's accept-with-carriage gate — a foreign
    // write is admitted only under the full §2b delegated carriage), so
    // the tx fails action-scoped and NOTHING reaches the sink, let
    // alone keys from its principal. The sink's own delegated
    // validation stays as backstop (its direct test below).
    const partialWave = newWave({ lease });
    runtime.installSealDestination(partialWave);
    const foreignScoped = runtime.getCell<{ value: number }>(
      foreign,
      "wave-delegated-scoped",
      undefined,
      undefined,
      "user",
    );
    const home = runtime.getCell<{ value: number }>(
      space,
      "wave-delegated-home",
      undefined,
    );
    const partialTx = runtime.edit();
    stampWaveRunContext(partialTx, {
      actionId: "provision-scoped-2",
      kind: "event-handler",
      eventId: "e-partial",
      acting,
      scopeKeyIdentity: { principal: acting.user, sessionId: acting.session },
      // no capabilityRef
    });
    partialTx.enableMultiSpaceWrites?.([foreign, space]);
    foreignScoped.withTx(partialTx).set({ value: 21 });
    home.withTx(partialTx).set({ value: 22 });
    const partialCommit = await partialTx.commit().settled;
    expect(partialCommit.error?.message ?? "").toContain(
      "foreign-space write refused at wave accumulation",
    );
    runtime.clearSealDestination();
    const outcome2 = await partialWave.commitWave(sink);
    await partialWave.settled();
    // Nothing sealed: the refused tx withdrew whole, the wave is vacuous.
    expect(outcome2.aborted).toBeUndefined();
    expect(outcome2.committedEventIds).toEqual([]);
  });

  it("Phase 5 backstop: the sink still refuses a foreign batch's scoped op without delegated carriage (protocol.md §2's delegated row)", async () => {
    const foreignSigner = await Identity.fromPassphrase(
      "wave sink backstop foreign space",
    );
    const foreign = foreignSigner.did() as MemorySpace;
    const foreignEngine = await server.engineForSpace(foreign);
    // Genesis first (OW31 B4): this pin is about the CARRIAGE refusal,
    // which sits behind the sink's INV-13 mirror.
    seedGenesisAcl(foreignEngine, foreign);
    const sink = new EngineWaveCommitSink({
      engineFor: () => foreignEngine,
      sessionId: executionLeaseHolder(`service:${space}`),
    });
    const refused = await sink.commitWave({
      space: foreign,
      home: false,
      basisSeq: 0,
      rebasedHeads: [],
      operations: [{
        op: "set",
        id: "of:backstop",
        scope: "user",
        value: { value: { v: 1 } },
      } as never],
      preconditions: [],
      annotations: [],
      consequenceOf: [],
      basisInstances: [],
      holder: undefined,
      // no delegated carriage
    });
    expect(refused.error?.message ?? "").toContain(
      "scoped write in a foreign wave batch refused",
    );
  });

  it("OW31 B4: a foreign data commit never lands before the genesis ACL — the sink mirrors INV-13 on the engine-direct plane", async () => {
    const foreignSigner = await Identity.fromPassphrase(
      "wave sink inv13 foreign space",
    );
    const foreign = foreignSigner.did() as MemorySpace;
    const foreignEngine = await server.engineForSpace(foreign);
    const sink = new EngineWaveCommitSink({
      engineFor: () => foreignEngine,
      sessionId: executionLeaseHolder(`service:${space}`),
    });
    const acting = "did:key:z6Mk-inv13-alice";
    const batchFor = (id: string) => ({
      space: foreign,
      home: false as const,
      basisSeq: 0,
      rebasedHeads: [],
      operations: [{
        op: "set",
        id,
        value: { value: { v: 1 } },
      } as never],
      preconditions: [],
      annotations: [],
      consequenceOf: [],
      basisInstances: [],
      holder: undefined,
      delegated: {
        actingPrincipal: acting,
        capabilityRef: "event-consequence:e-inv13",
      },
    });

    // Fresh engine (seq 0, no ACL): the data batch REFUSES — the
    // genesis ACL must be the space's first commit (INV-13's
    // precedence, protocol.md §2's genesis clause; session-plane
    // #validateAclCommit's mirror on the engine-direct plane).
    const refused = await sink.commitWave(batchFor("of:inv13-data"));
    expect(refused.error?.message ?? "").toContain("genesis");
    expect(Engine.serverSeq(foreignEngine)).toBe(0);

    // With the genesis ACL landed (seq 1, the space's first commit —
    // as creating the space writes it), the same batch applies at seq 2.
    Engine.applyCommit(foreignEngine, {
      sessionId: "inv13-genesis-session",
      space: foreign,
      principal: foreign,
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: `of:${foreign}`,
          value: { value: { [acting]: "OWNER" } },
        }],
      },
    });
    expect(Engine.serverSeq(foreignEngine)).toBe(1);
    const applied = await sink.commitWave(batchFor("of:inv13-data"));
    expect(applied.error).toBeUndefined();
    expect(applied.ok?.seq).toBe(2);
  });

  it("OW31 B3+B4: a provisioning wave into a space created for the acting user (owner = the acting user, genesis actor = the space) lands its data batch on the acl arm; replay converges; a space owned by someone else refuses the acting user on the acl arm", async () => {
    // The serving-side storage manager: a loopback factory over the SAME
    // shared server, recording each session's principal, through which the
    // provisioned space is created for the ACTING user before any wave
    // writes it.
    class BootstrapLoopbackFactory implements SessionFactory {
      readonly supportsAclBootstrap = true;
      readonly principals: string[] = [];
      readonly #server: MemoryV2Server.Server;

      constructor(server: MemoryV2Server.Server) {
        this.#server = server;
      }
      async create(
        targetSpace: MemorySpace,
        sessionSigner?: Signer,
        requested: MemoryV2Client.MountOptions = {},
      ) {
        this.principals.push(sessionSigner?.did() ?? "<anonymous>");
        const client = await MemoryV2Client.connect({
          instanceNames: namesInstancesByDefault(),
          transport: MemoryV2Client.loopback(this.#server),
        });
        const session = await client.mount(
          targetSpace,
          requested,
          (_space, _session, context) => ({
            invocation: {
              aud: context.audience,
              challenge: context.challenge.value,
            },
            authorization: { principal: sessionSigner?.did() },
          }),
        );
        return { client, session };
      }
    }
    class BootstrapStorageManager extends StorageManager {
      static overServer(
        options: Omit<StorageOptions, "memoryHost">,
        factory: SessionFactory,
      ): BootstrapStorageManager {
        return new BootstrapStorageManager(
          { ...options, memoryHost: new URL("memory://") },
          factory,
        );
      }
    }
    const serviceSigner = await Identity.fromPassphrase(
      "ow31 provisioning service",
    );
    const alice = "did:key:z6Mk-ow31-acting-alice";
    const factory = new BootstrapLoopbackFactory(server);
    const servingManager = BootstrapStorageManager.overServer(
      { as: serviceSigner },
      factory,
    );
    const provisioned = await servingManager.createSpace({ [alice]: "OWNER" });

    const lease = await liveLease();
    const provisionWave = (): WaveAccumulator =>
      new WaveAccumulator({
        space,
        basisSeq: Engine.serverSeq(engine),
        scopeKeyIdentity: {
          principal: signer.did(),
          sessionId: "ow31-wave-session",
        },
        replicaFor: (s) => storageManager.open(s).replica,
        lease,
        foreignWrites: "accept",
        // The REAL structural grant supply, as the serving loop wires it.
        foreignWriteGrant: async (s, acting) =>
          (await server.foreignWriteAuthorityFor(s, acting.user)).granted,
      });
    const sealProvision = async (wave: WaveAccumulator, value: number) => {
      runtime.installSealDestination(wave);
      const cell = runtime.getCell<{ value: number }>(
        provisioned,
        "ow31-provisioned-doc",
        undefined,
      );
      const home = runtime.getCell<{ value: number }>(
        space,
        "ow31-home-link",
        undefined,
      );
      const tx = runtime.edit();
      stampWaveRunContext(tx, {
        actionId: "ow31-provision",
        kind: "event-handler",
        eventId: "e-ow31",
        acting: { user: alice, session: "sess-ow31" },
        capabilityRef: "event-consequence:e-ow31",
      });
      tx.enableMultiSpaceWrites?.([provisioned, space]);
      cell.withTx(tx).set({ value });
      home.withTx(tx).set({ value: value + 1 });
      expect((await tx.commit().settled).error).toBeUndefined();
      runtime.clearSealDestination();
    };

    try {
      // The space's ACL grants the crossing, through the acting user's
      // OWNER.
      expect(await server.foreignWriteAuthorityFor(provisioned, alice))
        .toEqual({ granted: true });
      const wave1 = provisionWave();
      await sealProvision(wave1, 7);
      const pEngine = await server.engineForSpace(provisioned);
      const engines = new Map<MemorySpace, Engine.Engine>([
        [space, engine],
        [provisioned, pEngine],
      ]);
      const sink = new EngineWaveCommitSink({
        engineFor: (s) => engines.get(s)!,
        sessionId: executionLeaseHolder(`service:${space}`),
      });
      const outcome1 = await wave1.commitWave(sink);
      await wave1.settled();
      expect(outcome1.aborted).toBeUndefined();

      // The pins: commit #1 IS the ACL; owner = the acting user; the
      // genesis actor is the SPACE identity; the service appears
      // NOWHERE; the data batch landed at seq >= 2.
      expect(
        Engine.selectDocHead(pEngine, {
          id: `of:${provisioned}`,
          scopeKey: "space",
        }),
      ).toBe(1);
      const acl = await server.readDocument(provisioned, `of:${provisioned}`);
      expect(acl?.value).toEqual({ [alice]: "OWNER" });
      expect(
        Object.keys(acl?.value as Record<string, unknown>),
      ).not.toContain(serviceSigner.did());
      expect(factory.principals).toContain(provisioned);
      const dataHead = Engine.selectDocHead(pEngine, {
        id: runtime.getCell<{ value: number }>(
          provisioned,
          "ow31-provisioned-doc",
          undefined,
        ).getAsNormalizedFullLink().id,
        scopeKey: "space",
      });
      expect(dataHead).toBeGreaterThanOrEqual(2);

      // REPLAY (a kill between the foreign and home commits re-runs the
      // handler): the space's ACL grants the crossing again, the data
      // re-applies convergently, and the ACL stays the ONE user-owned
      // document at seq 1.
      const wave2 = provisionWave();
      await sealProvision(wave2, 7);
      const outcome2 = await wave2.commitWave(sink);
      await wave2.settled();
      expect(outcome2.aborted).toBeUndefined();
      expect(
        Engine.selectDocHead(pEngine, {
          id: `of:${provisioned}`,
          scopeKey: "space",
        }),
      ).toBe(1);
      expect(
        (await server.readDocument(provisioned, `of:${provisioned}`))?.value,
      ).toEqual({ [alice]: "OWNER" });

      // The MUTATION pin (B4 iii): a space created for someone else
      // refuses the acting user through its ACL, loudly.
      const wrongSpace = await servingManager.createSpace({
        "did:key:z6Mk-ow31-bob": "OWNER",
      });
      const wrongVerdict = await server.foreignWriteAuthorityFor(
        wrongSpace,
        alice,
      );
      expect(wrongVerdict).toEqual({
        granted: false,
        reason: `the ACL of ${wrongSpace} grants ${alice} nothing ` +
          "(WRITE required)",
      });
      expect(
        (await server.readDocument(wrongSpace, `of:${wrongSpace}`))?.value,
      ).toEqual({ "did:key:z6Mk-ow31-bob": "OWNER" });
    } finally {
      await servingManager.close();
    }
  });

  it("Phase 5 accept gate is an AUTHORIZATION boundary: an UNGRANTED crossing refuses action-scoped even with full carriage; the actor's own home space admits (protocol.md §2b; the F1 fix)", async () => {
    // The F1 finding: carriage (acting + capabilityRef) is minted for
    // every acting run, so a carriage-only gate authorized nothing —
    // any served pattern acting for any user could write ANY co-hosted
    // space. The gate now consults a REAL authorization predicate; here
    // it is wired to the memory server's structural grant supply
    // (foreignWriteAuthorityFor), exactly as the serving loop wires it.
    const actorSigner = await Identity.fromPassphrase("wave grant actor");
    const actor = actorSigner.did();
    const victimSigner = await Identity.fromPassphrase(
      "wave grant victim space",
    );
    const victim = victimSigner.did() as MemorySpace;
    // The victim space EXISTS (engine open) and carries no ACL: the
    // serving plane fails closed for it (fail-closed interim,
    // protocol.md §2 — the client path's populated-legacy compat is a
    // rollout accommodation, not a grant).
    await server.engineForSpace(victim);
    // The actor's home space EXISTS too, and its genesis ACL names the
    // actor OWNER: that entry, not the actor's DID being the space's, is
    // what grants the crossing into it.
    seedGenesisAcl(
      await server.engineForSpace(actor as MemorySpace),
      actor,
      actor,
    );

    let refusals = 0;
    const wave = new WaveAccumulator({
      space,
      basisSeq: Engine.serverSeq(engine),
      scopeKeyIdentity: {
        principal: signer.did(),
        sessionId: "wave-grant-session",
      },
      replicaFor: (s) => storageManager.open(s).replica,
      foreignWrites: "accept",
      foreignWriteGrant: async (s, acting) =>
        (await server.foreignWriteAuthorityFor(s, acting.user)).granted,
      onForeignWriteRefusal: () => {
        refusals += 1;
      },
    });
    runtime.installSealDestination(wave);
    try {
      // UNGRANTED: full §2b carriage, existing foreign space, no
      // authority — the review's concrete attack (a run acting for
      // alice writing a space alice holds nothing on). Pre-fix this
      // ADMITTED; it must refuse action-scoped, loud and counted.
      const ungrantedTarget = runtime.getCell<{ value: number }>(
        victim,
        "wave-grant-victim-doc",
        undefined,
      );
      const homeBeside = runtime.getCell<{ value: number }>(
        space,
        "wave-grant-home-doc",
        undefined,
      );
      const ungrantedTx = runtime.edit();
      stampWaveRunContext(ungrantedTx, {
        actionId: "provision-ungranted",
        kind: "event-handler",
        eventId: "e-ungranted",
        acting: { user: actor, session: "sess-1" },
        capabilityRef: "cap:test-grant",
      });
      ungrantedTx.enableMultiSpaceWrites?.([victim, space]);
      ungrantedTarget.withTx(ungrantedTx).set({ value: 1 });
      homeBeside.withTx(ungrantedTx).set({ value: 2 });
      const ungrantedCommit = await ungrantedTx.commit().settled;
      expect(ungrantedCommit.error?.message ?? "").toContain(
        "holds no structural write grant",
      );
      expect(refusals).toBe(1);

      // GRANTED (by the ACL): the SAME carriage shape targeting the
      // acting identity's OWN home space, whose ACL names it OWNER, is
      // admitted at the gate — the demanded wish bootstrap's sanctioned
      // §2b crossing.
      const ownTarget = runtime.getCell<{ value: number }>(
        actor as MemorySpace,
        "wave-grant-own-home-doc",
        undefined,
      );
      const homeBeside2 = runtime.getCell<{ value: number }>(
        space,
        "wave-grant-home-doc-2",
        undefined,
      );
      const grantedTx = runtime.edit();
      stampWaveRunContext(grantedTx, {
        actionId: "provision-own-home",
        kind: "event-handler",
        eventId: "e-own-home",
        acting: { user: actor, session: "sess-1" },
        capabilityRef: "cap:test-grant",
      });
      grantedTx.enableMultiSpaceWrites?.([actor as MemorySpace, space]);
      ownTarget.withTx(grantedTx).set({ value: 3 });
      homeBeside2.withTx(grantedTx).set({ value: 4 });
      const grantedCommit = await grantedTx.commit().settled;
      expect(grantedCommit.error).toBeUndefined();
      expect(refusals).toBe(1);
      expect(wave.foreignSpaces).toEqual([actor as MemorySpace]);
    } finally {
      runtime.clearSealDestination();
      wave.abandon("test-only");
      await wave.settled();
    }
  });

  it("Phase 5 accept gate cannot be configured VACUOUS: accept without an authority probe refuses at construction (the F1 fix)", () => {
    expect(() =>
      new WaveAccumulator({
        space,
        basisSeq: Engine.serverSeq(engine),
        scopeKeyIdentity: {
          principal: signer.did(),
          sessionId: "wave-vacuous-session",
        },
        replicaFor: (s) => storageManager.open(s).replica,
        foreignWrites: "accept",
      })
    ).toThrow("foreignWriteGrant");
  });

  it("stage F: a read in a space the run wrote nothing to folds the reader into a withdrawal (the discharged stage-D bound)", async () => {
    const foreignSigner = await Identity.fromPassphrase(
      "wave read-only space",
    );
    const foreign = foreignSigner.did() as MemorySpace;
    const foreignEngine = await server.engineForSpace(foreign);
    const lease = await liveLease();
    const engines = new Map<MemorySpace, Engine.Engine>([
      [space, engine],
      [foreign, foreignEngine],
    ]);
    const wave = newWave({ lease });
    runtime.installSealDestination(wave);

    const foreignDoc = runtime.getCell<{ value: number }>(
      foreign,
      "wave-foreign-input",
      undefined,
    );
    const homeIn = runtime.getCell<{ value: number }>(
      space,
      "wave-ro-home-in",
      undefined,
    );
    const homeOut = runtime.getCell<{ value: number }>(
      space,
      "wave-ro-home-out",
      undefined,
    );

    // Contribution 0: an event handler WRITES the foreign doc (multi-space
    // seal) and a home doc.
    const tx1 = runtime.edit();
    stampWaveRunContext(tx1, {
      actionId: "write-foreign",
      kind: "event-handler",
      eventId: "e-fw",
      acting: { user: "did:key:alice", session: "sess-1" },
      capabilityRef: "cap:test-grant",
    });
    tx1.enableMultiSpaceWrites?.([foreign, space]);
    foreignDoc.withTx(tx1).set({ value: 5 });
    homeIn.withTx(tx1).set({ value: 5 });
    expect((await tx1.commit().settled).error).toBeUndefined();

    // Contribution 1: a derivation READS the foreign doc (read-only in
    // that space — the tx seals only the home space) and writes home.
    const tx2 = runtime.edit();
    stampWaveRunContext(tx2, {
      actionId: "derive-from-foreign",
      kind: "derivation",
    });
    const seen = foreignDoc.withTx(tx2).get();
    homeOut.withTx(tx2).set({ value: (seen?.value ?? 0) + 1 });
    expect((await tx2.commit().settled).error).toBeUndefined();

    // A rival authored commit moves homeIn's head past the basis, which
    // REQUEUES contribution 0 (whole-doc set never commutes) — its
    // foreign write withdraws with it. Contribution 1 read that
    // withdrawn foreign write in a space it wrote nothing to: without
    // the sealSpaceReads handoff it would commit blind; with it, it
    // folds into the withdrawal.
    const homeInLink = homeIn.getAsNormalizedFullLink();
    Engine.applyCommit(engine, {
      sessionId: "rival-session",
      principal: "user:rival",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: homeInLink.id,
          value: { value: { value: 99 } },
        }],
      },
    });

    runtime.clearSealDestination();
    const sink = new EngineWaveCommitSink({
      engineFor: (s) => engines.get(s)!,
      sessionId: executionLeaseHolder(`service:${space}`),
    });
    const outcome = await wave.commitWave(sink);
    await wave.settled();

    expect(outcome.requeuedEventIds).toEqual(["e-fw"]);
    expect(outcome.dispositions[0]).toEqual({ kind: "requeued" });
    // The reader of the withdrawn foreign write dropped with it — nothing
    // derived from withdrawn state commits (serving-loop.md §3d).
    expect(outcome.dispositions[1]).toEqual({ kind: "dropped" });
    const outLink = homeOut.getAsNormalizedFullLink();
    expect(
      Engine.selectDocHead(engine, { id: outLink.id, scopeKey: "space" }),
    ).toBe(0);
  });

  it("warns for a read-only-space reader that sealed before the withdrawn writer without claiming it read that write", async () => {
    const foreignSigner = await Identity.fromPassphrase(
      "wave read-only space, reader first",
    );
    const foreign = foreignSigner.did() as MemorySpace;
    const foreignEngine = await server.engineForSpace(foreign);
    const lease = await liveLease();
    const engines = new Map<MemorySpace, Engine.Engine>([
      [space, engine],
      [foreign, foreignEngine],
    ]);
    const wave = newWave({ lease });
    runtime.installSealDestination(wave);

    const foreignDoc = runtime.getCell<{ value: number }>(
      foreign,
      "wave-ro-first-foreign",
      undefined,
    );
    const homeIn = runtime.getCell<{ value: number }>(
      space,
      "wave-ro-first-home-in",
      undefined,
    );
    const homeOut = runtime.getCell<{ value: number }>(
      space,
      "wave-ro-first-home-out",
      undefined,
    );

    // The reader seals first: the foreign doc holds nothing yet.
    const readerTx = runtime.edit();
    stampWaveRunContext(readerTx, {
      actionId: "derive-from-foreign",
      kind: "derivation",
    });
    const seen = foreignDoc.withTx(readerTx).get();
    expect(seen).toBeUndefined();
    homeOut.withTx(readerTx).set({ value: 1 });
    expect((await readerTx.commit().settled).error).toBeUndefined();

    const writerTx = runtime.edit();
    stampWaveRunContext(writerTx, {
      actionId: "write-foreign",
      kind: "event-handler",
      eventId: "e-fw",
      acting: { user: "did:key:alice", session: "sess-1" },
      capabilityRef: "cap:test-grant",
    });
    writerTx.enableMultiSpaceWrites?.([foreign, space]);
    foreignDoc.withTx(writerTx).set({ value: 5 });
    homeIn.withTx(writerTx).set({ value: 5 });
    expect((await writerTx.commit().settled).error).toBeUndefined();

    // A whole-doc set never commutes, so the writer's home write requeues
    // it, and its foreign write withdraws with it.
    Engine.applyCommit(engine, {
      sessionId: "rival-session",
      principal: "user:rival",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: homeIn.getAsNormalizedFullLink().id,
          value: { value: { value: 99 } },
        }],
      },
    });

    runtime.clearSealDestination();
    const sink = new EngineWaveCommitSink({
      engineFor: (s) => engines.get(s)!,
      sessionId: executionLeaseHolder(`service:${space}`),
    });
    const warnings: string[] = [];
    const warn = stub(console, "warn", (...args: unknown[]) => {
      warnings.push(args.map(String).join(" "));
    });
    let outcome: WaveCommitOutcome;
    try {
      outcome = await wave.commitWave(sink);
      await wave.settled();
    } finally {
      warn.restore();
    }

    expect(outcome.dispositions).toEqual([
      { kind: "dropped" },
      { kind: "requeued" },
    ]);
    const dropped = warnings.filter((line) =>
      line.includes("contribution-dropped")
    );
    expect(dropped).toHaveLength(1);
    expect(dropped[0]).toContain(
      `It read \`${foreignDoc.getAsNormalizedFullLink().id} space\` in ` +
        `${foreign}, which action=write-foreign kind=event-handler ` +
        `eventId=e-fw also wrote; that run was requeued. The match is by ` +
        `doc alone, so the read may predate that write.`,
    );
    expect(dropped[0]).not.toContain("written by action=write-foreign");
  });

  it("stage F: a bookkeeping contribution rebases commuting patches and carries derivedThrough; a semantic conflict drops it whole (Q4's sanctioned internal stamp kind)", async () => {
    const lease = await liveLease();
    const wave = newWave({ lease });
    runtime.installSealDestination(wave);

    const watermark = runtime.getCell<{ seq: number }>(
      space,
      "wave-watermark-doc",
      undefined,
    );
    const tx = runtime.edit();
    stampWaveRunContext(tx, {
      actionId: "serving-loop/watermark",
      kind: "bookkeeping",
    });
    watermark.withTx(tx).set({ seq: 41 });
    expect((await tx.commit().settled).error).toBeUndefined();

    runtime.clearSealDestination();
    const outcome = await wave.commitWave(newSink(), { derivedThrough: 41 });
    await wave.settled();
    expect(outcome.aborted).toBeUndefined();
    expect(outcome.dispositions).toEqual([{ kind: "committed" }]);
    const meta = engine.database.prepare(
      `SELECT class, derived_through FROM "commit" WHERE seq = :seq`,
    ).get({ seq: outcome.seq }) as { class: string; derived_through: number };
    expect(meta.class).toBe("derived");
    expect(meta.derived_through).toBe(41);

    // A raced bookkeeping write whose op does not commute DROPS whole —
    // no event exists to requeue; the loop re-derives its bookkeeping.
    const wave2 = newWave({ lease });
    runtime.installSealDestination(wave2);
    const tx2 = runtime.edit();
    stampWaveRunContext(tx2, {
      actionId: "serving-loop/watermark",
      kind: "bookkeeping",
    });
    watermark.withTx(tx2).set({ seq: 42 });
    expect((await tx2.commit().settled).error).toBeUndefined();
    const wmLink = watermark.getAsNormalizedFullLink();
    Engine.applyCommit(engine, {
      sessionId: "rival-session",
      principal: "user:rival",
      commit: {
        localSeq: 2,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: wmLink.id,
          value: { value: { seq: 999 } },
        }],
      },
    });
    runtime.clearSealDestination();
    const outcome2 = await wave2.commitWave(newSink(), { derivedThrough: 42 });
    await wave2.settled();
    expect(outcome2.dispositions[0]).toEqual({ kind: "dropped" });
    expect(outcome2.requeuedEventIds).toEqual([]);
    // The forged/raced authored value stands (protocol.md §1's open problem).
    const stored = Engine.readState(engine, { id: wmLink.id });
    expect(stored?.document).toEqual({ value: { seq: 999 } });
  });

  it("stage F+2: one wave batch holds TWO instances of ONE doc — the sink/engine fold at cardinality 2 (M1's write half)", async () => {
    const lease = await liveLease();
    const aliceKey = resolveScopeKey("user", {
      principal: "did:key:fan-alice",
      sessionId: "alice-s1",
    });
    const bobKey = resolveScopeKey("user", {
      principal: "did:key:fan-bob",
      sessionId: "bob-s1",
    });
    const outcome = await newSink().commitWave({
      space,
      home: true,
      basisSeq: Engine.serverSeq(engine),
      rebasedHeads: [],
      operations: [
        {
          op: "set",
          id: "of:fanout-two-instances" as never,
          scope: "user",
          value: { value: { total: 1 } },
        },
        {
          op: "set",
          id: "of:fanout-two-instances" as never,
          scope: "user",
          value: { value: { total: 2 } },
        },
      ] as never,
      preconditions: [],
      annotations: [
        { op: 0, scopeKey: aliceKey },
        { op: 1, scopeKey: bobKey },
      ],
      consequenceOf: [],
      basisInstances: [],
      holder: lease.holder,
    });
    expect(outcome.error).toBeUndefined();
    const rows = engine.database.prepare(
      `SELECT scope_key FROM revision WHERE id = :id ORDER BY scope_key`,
    ).all({ id: "of:fanout-two-instances" }) as { scope_key: string }[];
    expect(rows.map((r) => r.scope_key)).toEqual(
      [aliceKey, bobKey].sort(),
    );
    await lease.release();
  });

  it("stage F+2: two stamped runs with two demanded identities fold into one wave — per-run keys on writes and basis rows (M1 at cardinality 2)", async () => {
    const lease = await liveLease();

    // A shared space-scoped doc BOTH runs read, so each run's basis
    // rows have real content to pin per (action, instance).
    const seed = runtime.getCell<{ value: number }>(
      space,
      "wave-m1-fanout-seed",
      undefined,
    );
    const seedTx = runtime.edit();
    seed.withTx(seedTx).set({ value: 5 });
    expect((await seedTx.commit().settled).error).toBeUndefined();

    const wave = newWave({ lease });
    runtime.installSealDestination(wave);

    // Each demanded instance derives its OWN slot doc (the per-instance
    // result cells the byScope machinery keys — key-vocabulary §1 site
    // 3): the runs share NO local doc, which is what the landed depth
    // supports — the replica's per-instance READ keying (one doc, two
    // instances read locally) is the owed scheduler/replica follow-up,
    // and the same-doc ENGINE fold is pinned by the sink-level test
    // above.
    const identities = [
      { principal: "did:key:fan-alice", sessionId: "alice-s1" },
      { principal: "did:key:fan-bob", sessionId: "bob-s1" },
    ] as const;
    const cells = identities.map((_, index) =>
      runtime.getCell<{ value: number }>(
        space,
        `wave-m1-fanout-${index}`,
        undefined,
        undefined,
        "user",
      )
    );
    for (const [index, identity] of identities.entries()) {
      const tx = runtime.edit();
      stampWaveRunContext(tx, {
        actionId: "derive-fanout",
        kind: "derivation",
        scopeKeyIdentity: identity,
        actionScopeKey: resolveScopeKey("user", identity),
      });
      const base = seed.withTx(tx).get();
      cells[index].withTx(tx).set({ value: (base?.value ?? 0) + index + 1 });
      const committed = await tx.commit().settled;
      if (committed.error !== undefined) {
        throw new Error(
          `run ${index} seal failed: ${committed.error.message}`,
        );
      }
    }

    runtime.clearSealDestination();
    const outcome = await wave.commitWave(newSink());
    await wave.settled();
    expect(outcome.aborted).toBeUndefined();
    expect(outcome.supersededWrites).toBe(0);

    // Each run's write keyed by ITS demanded instance — never the
    // wave-level identity's.
    for (const [index, identity] of identities.entries()) {
      const link = cells[index].getAsNormalizedFullLink();
      const rows = engine.database.prepare(
        `SELECT scope_key FROM revision WHERE id = :id`,
      ).all({ id: link.id }) as { scope_key: string }[];
      expect(rows.map((r) => r.scope_key)).toEqual([
        resolveScopeKey("user", identity),
      ]);
    }
    // ONE wave commit carried both runs; basis rows keyed per
    // (action, instance) — §3b's overwrite unit at cardinality 2. Each
    // instance's rows carry the run's REAL read of the shared seed.
    const seedId = seed.getAsNormalizedFullLink().id;
    for (const identity of identities) {
      const basis = selectSchedulerBasisRows(engine, {
        branch: "",
        action: "derive-fanout",
        actionScopeKey: resolveScopeKey("user", identity),
      });
      expect(basis.length).toBeGreaterThanOrEqual(1);
      expect(basis.some((row) => row.entity === seedId)).toBe(true);
    }
  });

  it("stage F: M1 — a run's per-run scopeKeyIdentity keys its scoped writes and basis rows (the demand-supplied instance)", async () => {
    const lease = await liveLease();

    // Seed a doc the run READS, so its basis rows have content to pin.
    const seed = runtime.getCell<{ value: number }>(
      space,
      "wave-m1-seed",
      undefined,
    );
    const seedTx = runtime.edit();
    seed.withTx(seedTx).set({ value: 2 });
    expect((await seedTx.commit().settled).error).toBeUndefined();
    const seedSeq = Engine.serverSeq(engine);

    const wave = newWave({ lease });
    runtime.installSealDestination(wave);

    const scoped = runtime.getCell<{ value: number }>(
      space,
      "wave-m1-scoped",
      undefined,
      undefined,
      "user",
    );
    const tx = runtime.edit();
    stampWaveRunContext(tx, {
      actionId: "derive-for-bob",
      kind: "derivation",
      // The demand supplied bob's instance identity (scopes.md §5): the
      // run reads and writes AS that instance, not as the wave-level
      // (service/session) identity.
      scopeKeyIdentity: { principal: "did:key:bob", sessionId: "bob-s1" },
      actionScopeKey: "user:did%3Akey%3Abob",
    });
    const base = seed.withTx(tx).get();
    scoped.withTx(tx).set({ value: (base?.value ?? 0) + 1 });
    expect((await tx.commit().settled).error).toBeUndefined();

    runtime.clearSealDestination();
    const outcome = await wave.commitWave(newSink());
    await wave.settled();
    expect(outcome.aborted).toBeUndefined();

    const link = scoped.getAsNormalizedFullLink();
    const rows = engine.database.prepare(
      `SELECT scope_key FROM revision WHERE id = :id`,
    ).all({ id: link.id }) as { scope_key: string }[];
    expect(rows.map((r) => r.scope_key)).toEqual(["user:did%3Akey%3Abob"]);
    // The basis rows land UNDER BOB'S instance key (never the wave-level
    // identity's), and carry the run's actual read.
    const basis = selectSchedulerBasisRows(engine, {
      branch: "",
      action: "derive-for-bob",
      actionScopeKey: "user:did%3Akey%3Abob",
    });
    const seedLink = seed.getAsNormalizedFullLink();
    const seedRow = basis.find((row) => row.entity === seedLink.id);
    expect(seedRow).toEqual({
      entitySpace: space,
      entity: seedLink.id,
      entityScopeKey: "space",
      seq: seedSeq,
    });
    // And NOT under the wave-level identity.
    const misKeyed = selectSchedulerBasisRows(engine, {
      branch: "",
      action: "derive-for-bob",
      actionScopeKey: "space",
    });
    expect(misKeyed).toEqual([]);
  });

  it("stage A: S4 clearance in BOTH directions — an action whose TRUE key changes across waves has its stranded rows cleared (user→space clears the stamped user key; space→user clears the broader `space` key), and a real row set in the same wave under a stranded key is never overwritten by a clearance (mutations: no clearance / no guard → red)", async () => {
    // The independent review's finding 3: the shipped S4 pins asserted
    // only that rows are not WRITTEN under a stranded key; none had a
    // previously-stranded row to CLEAR. Here the same action (one
    // actionId, one demand stamp `user:bob`) discovers a different scope
    // in successive waves, and each wave must clear the rows the previous
    // one left under the key that is now stranded.
    const lease = await liveLease();
    // One sink for the whole test: the engine's replay guard keys on the
    // sink's (session, localSeq), so per-wave sinks would collide.
    const sink = newSink();
    const bobIdentity = { principal: "did:key:s4-bob", sessionId: "bob-s1" };
    const bobKey = resolveScopeKey("user", bobIdentity);
    const spaceDoc = runtime.getCell<{ value: number }>(
      space,
      "wave-s4-clear-space-input",
      undefined,
    );
    const userDoc = runtime.getCell<{ value: number }>(
      space,
      "wave-s4-clear-user-input",
      undefined,
      undefined,
      "user",
    );
    const output = runtime.getCell<{ value: number }>(
      space,
      "wave-s4-clear-output",
      undefined,
    );
    {
      const seedTx = runtime.edit();
      spaceDoc.withTx(seedTx).set({ value: 1 });
      expect((await seedTx.commit().settled).error).toBeUndefined();
    }
    const runOnce = async (
      actionId: string,
      reads: "space" | "user",
      valueOut: number,
    ) => {
      const wave = newWave({ lease });
      runtime.installSealDestination(wave);
      const tx = runtime.edit();
      stampWaveRunContext(tx, {
        actionId,
        kind: "derivation",
        scopeKeyIdentity: bobIdentity,
        // Bob's demand stamps his USER instance in every wave.
        actionScopeKey: bobKey,
      });
      if (reads === "space") {
        spaceDoc.withTx(tx).get();
      } else {
        userDoc.withTx(tx).get(); // discovers `user` (Bob's instance)
      }
      // The write stays space-scoped so only the READS decide the
      // discovered scope (the tx ratchet is read-driven).
      output.withTx(tx).set({ value: valueOut });
      expect((await tx.commit().settled).error).toBeUndefined();
      runtime.clearSealDestination();
      const outcome = await wave.commitWave(sink);
      await wave.settled();
      expect(outcome.aborted).toBeUndefined();
    };
    const rowsUnder = (actionId: string, key: string) =>
      selectSchedulerBasisRows(engine, {
        branch: "",
        action: actionId,
        actionScopeKey: key,
      });

    // Direction 1 (user → space): wave 1 discovers Bob's user instance →
    // rows under `user:bob`; wave 2 reads only space → true key `space`,
    // and the stamped `user:bob` is now stranded → its rows are CLEARED.
    await runOnce("s4-clear-broaden", "user", 1);
    expect(rowsUnder("s4-clear-broaden", bobKey).length).toBeGreaterThan(0);
    await runOnce("s4-clear-broaden", "space", 2);
    expect(rowsUnder("s4-clear-broaden", "space").length).toBeGreaterThan(0);
    expect(rowsUnder("s4-clear-broaden", bobKey)).toEqual([]);

    // Direction 2 (space → user): wave 1 reads only space → rows under
    // `space`; wave 2 discovers Bob's user instance → true key `user:bob`,
    // and the broader `space` key on his chain is stranded → CLEARED.
    await runOnce("s4-clear-narrow", "space", 1);
    expect(rowsUnder("s4-clear-narrow", "space").length).toBeGreaterThan(0);
    await runOnce("s4-clear-narrow", "user", 2);
    expect(rowsUnder("s4-clear-narrow", bobKey).length).toBeGreaterThan(0);
    expect(rowsUnder("s4-clear-narrow", "space")).toEqual([]);

    // The guard: two contributions of ONE action in ONE wave — a
    // space-discovering run (real rows under `space`) sealed FIRST, then
    // Bob's user-discovering run whose stranded set names `space`. The
    // clearance must not overwrite the real row set already recorded in
    // this wave under that key.
    {
      const wave = newWave({ lease });
      runtime.installSealDestination(wave);
      const spaceRun = runtime.edit();
      stampWaveRunContext(spaceRun, {
        actionId: "s4-clear-guard",
        kind: "derivation",
        // The wave-level identity, no per-run stamp: true key `space`.
      });
      spaceDoc.withTx(spaceRun).get();
      output.withTx(spaceRun).set({ value: 10 });
      expect((await spaceRun.commit().settled).error).toBeUndefined();
      const bobRun = runtime.edit();
      stampWaveRunContext(bobRun, {
        actionId: "s4-clear-guard",
        kind: "derivation",
        scopeKeyIdentity: bobIdentity,
        actionScopeKey: bobKey,
      });
      userDoc.withTx(bobRun).get();
      const bobOut = runtime.getCell<{ value: number }>(
        space,
        "wave-s4-clear-guard-bob-output",
        undefined,
      );
      bobOut.withTx(bobRun).set({ value: 11 });
      expect((await bobRun.commit().settled).error).toBeUndefined();
      runtime.clearSealDestination();
      const outcome = await wave.commitWave(sink);
      await wave.settled();
      expect(outcome.aborted).toBeUndefined();
      expect(rowsUnder("s4-clear-guard", "space").length).toBeGreaterThan(0);
      expect(rowsUnder("s4-clear-guard", bobKey).length).toBeGreaterThan(0);
    }
  });

  it("stage F: M1 — the run context survives sample()/sink() transaction wrappers (r3739139477: the stamp is on the ORIGINAL tx; a wrapped scoped read must not fall back to the service identity)", async () => {
    const tx = runtime.edit();
    const context = {
      actionId: "wrapped-read",
      kind: "derivation" as const,
      scopeKeyIdentity: {
        principal: "did:key:wrap-alice",
        sessionId: "alice-s1",
      },
      actionScopeKey: resolveScopeKey("user", {
        principal: "did:key:wrap-alice",
        sessionId: "alice-s1",
      }),
    };
    stampWaveRunContext(tx, context);
    // The three wrapper shapes Cell.sample()/Cell.sink() and the
    // duplicate-work comparator mint. Pre-fix, waveRunContextOf keyed
    // strictly on object identity and returned undefined for all of
    // them — schema.ts's traversal context then resolved scoped reads
    // against runtime.scopeKeyIdentity (the SERVICE session on a
    // serving runtime): wrong scope instance, tracker keys recorded
    // under the service session.
    expect(waveRunContextOf(createNonReactiveTransaction(tx)))
      .toBe(context);
    expect(waveRunContextOf(createDuplicateWorkTransaction(tx)))
      .toBe(context);
    expect(waveRunContextOf(createChildCellTransaction(tx, runtime.edit())))
      .toBe(context);
    // Nested wrapping (sample() inside a sink() callback) unwraps too.
    expect(
      waveRunContextOf(
        createNonReactiveTransaction(createDuplicateWorkTransaction(tx)),
      ),
    ).toBe(context);
    // An UNSTAMPED tx stays undefined through a wrapper — the walk
    // must not invent a context.
    expect(waveRunContextOf(createNonReactiveTransaction(runtime.edit())))
      .toBeUndefined();
    await tx.abort();
  });

  it("stage F: a bookkeeping PATCH racing a DISJOINT authored patch REBASES and commits (the live rebase arm)", async () => {
    const lease = await liveLease();

    // Materialize the doc first so later writes are patches.
    const doc = runtime.getCell<{ seq: number; other?: number }>(
      space,
      "wave-bookkeeping-rebase",
      undefined,
    );
    const seedTx = runtime.edit();
    doc.withTx(seedTx).set({ seq: 1, other: 0 });
    expect((await seedTx.commit().settled).error).toBeUndefined();

    const wave = newWave({ lease });
    runtime.installSealDestination(wave);
    const tx = runtime.edit();
    stampWaveRunContext(tx, {
      actionId: "serving-loop/watermark",
      kind: "bookkeeping",
    });
    doc.withTx(tx).key("seq").set(9);
    expect((await tx.commit().settled).error).toBeUndefined();

    // A concurrent authored PATCH to a DISJOINT field: commutes, so the
    // bookkeeping advance rebases instead of dropping.
    const link = doc.getAsNormalizedFullLink();
    Engine.applyCommit(engine, {
      sessionId: "rival-session",
      principal: "user:rival",
      commit: {
        localSeq: 3,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "patch",
          id: link.id,
          patches: [{ op: "replace", path: "/value/other", value: 7 }],
        }],
      },
    });

    runtime.clearSealDestination();
    const outcome = await wave.commitWave(newSink());
    await wave.settled();
    expect(outcome.aborted).toBeUndefined();
    expect(outcome.dispositions[0]).toEqual({ kind: "committed" });
    // Both survive: the concurrent field AND the rebased advance.
    const stored = Engine.readState(engine, { id: link.id });
    expect(stored?.document).toEqual({ value: { seq: 9, other: 7 } });
  });

  it("reinstantiates a piece once after an immediate stale-read refusal", async () => {
    const witness = await stoppedWitnessPiece(
      "wave-piece-instantiate-stale-read",
    );
    let pieceInstantiationSeals = 0;
    let readinessCalls = 0;
    const failures: unknown[] = [];
    runtime.pieceStartCommitFailureObserver = ({ error }) => {
      failures.push(error);
    };
    // The refusal names a REAL document, in the shape `toRejectedError`
    // hands the runner: the engine's message plus the conflict descriptor
    // parsed out of it. Readiness has two halves — the wire's `readyToRetry`
    // gate and the named document's pull — and a refusal carrying no
    // `conflict` silently exercises only the first.
    const conflicted = witness.cell.getAsNormalizedFullLink().id;
    const pulled: string[] = [];
    const provider = runtime.storageManager.open(space);
    const providerSync = provider.sync.bind(provider);
    (provider as { sync: typeof provider.sync }).sync = ((
      ...args: Parameters<typeof provider.sync>
    ) => {
      pulled.push(String(args[0]));
      return providerSync(...args);
    }) as typeof provider.sync;
    const staleRead = {
      name: "ConflictError" as const,
      message: `stale confirmed read: ${conflicted} at seq 0 ` +
        "conflicted with seq 1",
      conflict: { space, the: "application/json", of: conflicted },
      readyToRetry: () => {
        readinessCalls += 1;
        return Promise.resolve();
      },
    };
    runtime.installSealDestination({
      seal: (tx) => {
        if (
          !waveRunContextOf(tx)?.actionId.startsWith("piece-instantiate/")
        ) {
          return tx.tx.commit().settled;
        }
        pieceInstantiationSeals += 1;
        if (pieceInstantiationSeals === 1) {
          return Promise.resolve({ error: staleRead as never });
        }
        return tx.tx.commit().settled;
      },
    }, {
      runStamper: (tx, info) =>
        stampWaveRunContext(tx, {
          actionId: info.actionId,
          kind: info.kind,
        }),
    });

    expect(await runtime.start(witness.cell)).toBe(true);
    await runtime.idle();
    await runtime.runner.idlePieceInstantiationSettlements();

    expect(pieceInstantiationSeals).toBe(2);
    expect(readinessCalls).toBe(1);
    expect(
      pulled,
      "readiness must also pull the conflicted document, so the retry's " +
        "write carries its true version instead of re-asserting seq 0",
    ).toContain(conflicted);
    expect(
      failures,
      "a refusal the retry repaired is not a structure-load failure",
    ).toEqual([]);
    expect(witness.instantiations()).toBe(3);
    expect(witness.lastRunInstantiation()).toBe(3);
  });

  describe("off the flag", () => {
    // Off the flag the refusal reaches the instantiation commit directly, not
    // through a seal destination, which an OFF runtime refuses. The
    // instantiate transaction names itself through `stampServerRun`, which an
    // OFF runtime still calls even though it records nothing, and that is the
    // handle used here: a start mints several transactions, so intercepting
    // merely the first would not say which one was refused.

    type CommitReceipt = ReturnType<IExtendedStorageTransaction["commit"]>;

    // Runs `body` against a runtime with the flag off, connected to the
    // test's server, and disposes of the runtime afterwards.
    const withOffRuntime = async (
      body: (offRuntime: Runtime) => Promise<void>,
    ): Promise<void> => {
      const offManager = EmulatedStorageManager.connectTo(server, {
        as: signer,
      });
      const offRuntime = new Runtime({
        apiUrl: new URL(import.meta.url),
        storageManager: offManager,
        experimental: { serverExecution: false },
      });
      try {
        await body(offRuntime);
      } finally {
        await offRuntime.dispose();
        await offManager.close();
      }
    };

    // Hands each piece-instantiate commit `offRuntime` makes to `commit`,
    // with the attempt number, counting from 1, the transaction, and the
    // commit it replaces. Returns what a test reads afterwards: the attempts,
    // the readiness waits the recovery made, and the start failures reported.
    const interceptInstantiateCommits = (
      offRuntime: Runtime,
      commit: (
        attempt: number,
        tx: IExtendedStorageTransaction,
        original: () => CommitReceipt,
      ) => CommitReceipt,
    ) => {
      const instantiateTxs = new WeakSet<object>();
      const originalStamp = offRuntime.stampServerRun.bind(offRuntime);
      (offRuntime as { stampServerRun: typeof offRuntime.stampServerRun })
        .stampServerRun = ((
          tx: Parameters<typeof offRuntime.stampServerRun>[0],
          info: Parameters<typeof offRuntime.stampServerRun>[1],
        ) => {
          if (info.actionId.startsWith("piece-instantiate/")) {
            instantiateTxs.add(tx);
          }
          return originalStamp(tx, info);
        }) as typeof offRuntime.stampServerRun;

      let attempts = 0;
      const originalEdit = offRuntime.edit.bind(offRuntime);
      (offRuntime as { edit: typeof offRuntime.edit }).edit = ((
        ...args: Parameters<typeof offRuntime.edit>
      ) => {
        const tx = originalEdit(...args);
        const original = tx.commit.bind(tx);
        (tx as { commit: typeof tx.commit }).commit = (() => {
          if (!instantiateTxs.has(tx)) return original();
          attempts += 1;
          return commit(attempts, tx, original);
        }) as typeof tx.commit;
        return tx;
      }) as typeof offRuntime.edit;

      let readinessCalls = 0;
      const originalReadiness = offRuntime.awaitCommitRetryReadiness.bind(
        offRuntime,
      );
      offRuntime.awaitCommitRetryReadiness = ((
        ...args: Parameters<typeof offRuntime.awaitCommitRetryReadiness>
      ) => {
        readinessCalls += 1;
        return originalReadiness(...args);
      }) as typeof offRuntime.awaitCommitRetryReadiness;

      const failures: unknown[] = [];
      offRuntime.pieceStartCommitFailureObserver = ({ error }) => {
        failures.push(error);
      };

      return {
        attempts: () => attempts,
        readinessCalls: () => readinessCalls,
        failures,
      };
    };

    // A stale-read refusal of `id`, in the shape `toRejectedError` hands the
    // runner. The read is at a seq above `0`: a revision another writer moved
    // past, which off the flag means another client raced. A read claiming
    // the document absent is the absence refusal instead.
    const staleReadOf = (id: string) => {
      const conflict = { space, the: "application/json", of: id };
      return {
        name: "ConflictError" as const,
        message: `stale confirmed read: ${id} at seq 1 conflicted with seq 2`,
        conflict: { ...conflict, seq: 1 },
        conflicts: [{ ...conflict, seq: 1 }],
        readyToRetry: () => Promise.resolve(),
      };
    };

    // Refuses `tx`'s commit with `error`, as storage would.
    const refuseCommit = (
      tx: IExtendedStorageTransaction,
      error: { message: string },
    ): CommitReceipt => {
      tx.abort(error.message);
      return createTransactionCommitReceipt(
        Promise.resolve({ error: error as never }),
      );
    };

    it("reinstantiates a piece once after the server refuses its instantiation for a read another client's write made stale", async () => {
      // The refusal here is the engine's own. Another session commits to the
      // piece's document after the instantiation read it, directly to the
      // engine, so this runtime's replica has not seen the write when the
      // instantiation commits, and the server judges the read stale.

      await withOffRuntime(async (offRuntime) => {
        const witness = await stoppedWitnessPiece(
          "off-piece-instantiate-server-conflict",
          { on: offRuntime },
        );
        const id = witness.cell.getAsNormalizedFullLink().id;
        const firstVerdicts: unknown[] = [];
        const counts = interceptInstantiateCommits(
          offRuntime,
          (attempt, _tx, original) => {
            if (attempt > 1) return original();
            Engine.applyCommit(engine, {
              sessionId: "rival-session",
              principal: signer.did(),
              commit: {
                localSeq: 1,
                reads: { confirmed: [], pending: [] },
                operations: [{
                  op: "patch",
                  id,
                  patches: [{
                    op: "replace",
                    path: "/value/witness",
                    value: 100,
                  }],
                }],
              },
            });
            return createTransactionCommitReceipt(
              original().settled.then((settled) => {
                firstVerdicts.push(settled.error);
                return settled;
              }),
            );
          },
        );

        const started = await offRuntime.start(witness.cell);
        await offRuntime.idle();
        await offRuntime.runner.idlePieceInstantiationSettlements();

        expect(firstVerdicts).toHaveLength(1);
        expect(
          isStaleReadConflict(
            firstVerdicts[0] as { name?: string; message?: string },
          ),
          "the first instantiation commit must be refused as a stale read",
        ).toBe(true);
        expect(started).toBe(true);
        expect(counts.attempts()).toBe(2);
        expect(counts.readinessCalls()).toBe(1);
        expect(counts.failures).toEqual([]);
        expect(witness.instantiations()).toBe(3);
        expect(witness.lastRunInstantiation()).toBe(3);
        expect(
          (Engine.readState(engine, { id })?.document as {
            value?: { witness?: number };
          })?.value?.witness,
          "the retry's setup write is the one stored",
        ).toBe(3);
      });
    });

    it("reinstantiates a piece once after another client's write reaches its replica between its instantiation's read and commit", async () => {
      // The refusal here is the replica's own: another client's write lands
      // in this runtime's replica after the instantiation read the document,
      // so the commit's consistency check fails before anything is sent.

      await withOffRuntime(async (offRuntime) => {
        const id = "off-piece-instantiate-replica-conflict";
        const witness = await stoppedWitnessPiece(id, { on: offRuntime });
        const rivalManager = EmulatedStorageManager.connectTo(server, {
          as: signer,
        });
        const rival = new Runtime({
          apiUrl: new URL(import.meta.url),
          storageManager: rivalManager,
          experimental: { serverExecution: false },
        });
        try {
          const rivalCell = rival.getCell<{ witness?: number }>(
            space,
            id,
            undefined,
          );
          await rivalCell.sync();
          const firstVerdicts: unknown[] = [];
          const counts = interceptInstantiateCommits(
            offRuntime,
            (attempt, _tx, original) => {
              if (attempt > 1) return original();
              return createTransactionCommitReceipt((async () => {
                const rivalTx = rival.edit();
                rivalCell.withTx(rivalTx).key("witness").set(100);
                expect((await rivalTx.commit().settled).error)
                  .toBeUndefined();
                const settled = await original().settled;
                firstVerdicts.push(settled.error);
                return settled;
              })());
            },
          );

          const started = await offRuntime.start(witness.cell);
          await offRuntime.idle();
          await offRuntime.runner.idlePieceInstantiationSettlements();

          expect(firstVerdicts).toHaveLength(1);
          expect(
            isStorageTransactionInconsistent(
              firstVerdicts[0] as { name?: string },
            ),
            "the first instantiation commit must fail its consistency check",
          ).toBe(true);
          expect(started).toBe(true);
          expect(counts.attempts()).toBe(2);
          expect(counts.failures).toEqual([]);
          expect(witness.instantiations()).toBe(3);
          expect(witness.lastRunInstantiation()).toBe(3);
          expect(
            (Engine.readState(engine, {
              id: witness.cell.getAsNormalizedFullLink().id,
            })?.document as { value?: { witness?: number } })?.value
              ?.witness,
            "the retry's setup write is the one stored",
          ).toBe(3);
        } finally {
          await rival.dispose();
          await rivalManager.close();
        }
      });
    });

    it("reinstantiates a piece once after an immediate stale-read refusal", async () => {
      await withOffRuntime(async (offRuntime) => {
        const witness = await stoppedWitnessPiece(
          "off-piece-instantiate-stale-read",
          { on: offRuntime },
        );
        const staleRead = staleReadOf(
          witness.cell.getAsNormalizedFullLink().id,
        );
        const counts = interceptInstantiateCommits(
          offRuntime,
          (attempt, tx, original) =>
            attempt === 1 ? refuseCommit(tx, staleRead) : original(),
        );

        const started = await offRuntime.start(witness.cell);
        await offRuntime.idle();
        await offRuntime.runner.idlePieceInstantiationSettlements();

        expect(started).toBe(true);
        expect(counts.attempts()).toBe(2);
        expect(counts.readinessCalls()).toBe(1);
        expect(counts.failures).toEqual([]);
        expect(witness.instantiations()).toBe(3);
        expect(witness.lastRunInstantiation()).toBe(3);
      });
    });

    // The two refusals this replica makes of a commit that read through
    // another commit's layer once that commit is refused or dropped.
    for (
      const message of [
        "pending dependency rejected: localSeq=7",
        "pending dependency dropped locally: localSeq=7",
      ]
    ) {
      it(`reinstantiates a piece once after a ${JSON.stringify(message.split(":")[0])} refusal`, async () => {
        await withOffRuntime(async (offRuntime) => {
          const witness = await stoppedWitnessPiece(
            `off-piece-instantiate-${
              message.split(":")[0].replaceAll(" ", "-")
            }`,
            { on: offRuntime },
          );
          const deadDependency = {
            name: "ConflictError" as const,
            message,
            readyToRetry: () => Promise.resolve(),
          };
          const counts = interceptInstantiateCommits(
            offRuntime,
            (attempt, tx, original) =>
              attempt === 1 ? refuseCommit(tx, deadDependency) : original(),
          );

          expect(await offRuntime.start(witness.cell)).toBe(true);
          await offRuntime.idle();
          await offRuntime.runner.idlePieceInstantiationSettlements();

          expect(counts.attempts()).toBe(2);
          expect(counts.readinessCalls()).toBe(1);
          expect(counts.failures).toEqual([]);
          expect(witness.instantiations()).toBe(3);
          expect(witness.lastRunInstantiation()).toBe(3);
        });
      });
    }

    it("reinstantiates a piece after successive stale-read refusals while rounds remain", async () => {
      await withOffRuntime(async (offRuntime) => {
        const witness = await stoppedWitnessPiece(
          "off-piece-instantiate-stale-read-twice",
          { on: offRuntime },
        );
        const staleRead = staleReadOf(
          witness.cell.getAsNormalizedFullLink().id,
        );
        const counts = interceptInstantiateCommits(
          offRuntime,
          (attempt, tx, original) =>
            attempt <= 2 ? refuseCommit(tx, staleRead) : original(),
        );

        expect(await offRuntime.start(witness.cell)).toBe(true);
        await offRuntime.idle();
        await offRuntime.runner.idlePieceInstantiationSettlements();

        expect(counts.attempts()).toBe(3);
        expect(counts.readinessCalls()).toBe(2);
        expect(counts.failures).toEqual([]);
        expect(witness.instantiations()).toBe(4);
        expect(witness.lastRunInstantiation()).toBe(4);
      });
    });

    it("tears down once its rounds over stale reads are spent", async () => {
      await withOffRuntime(async (offRuntime) => {
        const witness = await stoppedWitnessPiece(
          "off-piece-instantiate-stale-read-unbounded",
          { on: offRuntime },
        );
        const staleRead = staleReadOf(
          witness.cell.getAsNormalizedFullLink().id,
        );
        let refusing = true;
        const counts = interceptInstantiateCommits(
          offRuntime,
          (_attempt, tx, original) =>
            refusing ? refuseCommit(tx, staleRead) : original(),
        );

        // The start resolves before its commit settles.
        expect(await offRuntime.start(witness.cell)).toBe(true);
        await offRuntime.idle();
        await offRuntime.runner.idlePieceInstantiationSettlements();

        // The first attempt and five rounds, the bound a retrying writer
        // takes, and the last refusal retires the registration and reports
        // the loss.
        expect(counts.attempts()).toBe(6);
        expect(counts.readinessCalls()).toBe(5);
        expect(counts.failures).toEqual([staleRead]);
        expect(witness.instantiations()).toBe(7);

        // Retired, not wedged: a later start sets the piece up afresh.
        refusing = false;
        expect(await offRuntime.start(witness.cell)).toBe(true);
        await offRuntime.idle();
        await offRuntime.runner.idlePieceInstantiationSettlements();
        expect(witness.instantiations()).toBe(8);
      });
    });
  });

  // A refusal claiming `id` in `inSpace` absent: a confirmed read of it at
  // seq 0, as the engine names one.
  const absenceOf = (id: string, inSpace: MemorySpace = space) => ({
    name: "ConflictError" as const,
    message: `stale confirmed read: ${id} at seq 0 conflicted with seq 1`,
    conflict: { space: inSpace, the: "application/json", of: id, seq: 0 },
    conflicts: [{ space: inSpace, the: "application/json", of: id, seq: 0 }],
    readyToRetry: () => Promise.resolve(),
  });

  // Refuses the piece's instantiation commits with what `refusal` returns
  // for each attempt, counting from 1, and commits the rest. Resolves with
  // the number of attempts and the start failures reported.
  const startRefusingInstantiations = async (
    witness: Awaited<ReturnType<typeof stoppedWitnessPiece>>,
    refusal: (attempt: number) => unknown,
  ) => {
    let attempts = 0;
    const failures: unknown[] = [];
    runtime.pieceStartCommitFailureObserver = ({ error }) => {
      failures.push(error);
    };
    runtime.installSealDestination({
      seal: (tx) => {
        if (
          !waveRunContextOf(tx)?.actionId.startsWith("piece-instantiate/")
        ) {
          return tx.tx.commit().settled;
        }
        attempts += 1;
        const error = refusal(attempts);
        if (error !== undefined) {
          return Promise.resolve({ error: error as never });
        }
        return tx.tx.commit().settled;
      },
    }, {
      runStamper: (tx, info) =>
        stampWaveRunContext(tx, {
          actionId: info.actionId,
          kind: info.kind,
        }),
    });
    expect(await runtime.start(witness.cell)).toBe(true);
    await runtime.idle();
    await runtime.runner.idlePieceInstantiationSettlements();
    return { attempts, failures };
  };

  // A stale-read refusal of the witness piece's own document, counting the
  // catch-ups the recovery waits for.
  const staleReadOfWitness = (
    witness: Awaited<ReturnType<typeof stoppedWitnessPiece>>,
  ) => {
    const conflicted = witness.cell.getAsNormalizedFullLink().id;
    let readinessCalls = 0;
    const refusal = {
      name: "ConflictError" as const,
      message: `stale confirmed read: ${conflicted} at seq 1 ` +
        "conflicted with seq 2",
      conflict: { space, the: "application/json", of: conflicted, seq: 1 },
      readyToRetry: () => {
        readinessCalls += 1;
        return Promise.resolve();
      },
    };
    return { refusal, readinessCalls: () => readinessCalls };
  };

  it("reinstantiates a piece after successive stale-read refusals while rounds remain", async () => {
    // Each concurrent write that lands while a retry is in flight costs one
    // round, and the retry after the last of them commits.

    const witness = await stoppedWitnessPiece(
      "wave-piece-instantiate-stale-read-twice",
    );
    const staleRead = staleReadOfWitness(witness);

    const { attempts, failures } = await startRefusingInstantiations(
      witness,
      (attempt) => attempt <= 2 ? staleRead.refusal : undefined,
    );

    expect(attempts).toBe(3);
    expect(staleRead.readinessCalls()).toBe(2);
    expect(failures).toEqual([]);
    expect(witness.instantiations()).toBe(4);
    expect(witness.lastRunInstantiation()).toBe(4);
  });

  it("tears down once its rounds over stale reads are spent", async () => {
    const witness = await stoppedWitnessPiece(
      "wave-piece-instantiate-stale-read-unbounded",
    );
    const staleRead = staleReadOfWitness(witness);

    const { attempts, failures } = await startRefusingInstantiations(
      witness,
      () => staleRead.refusal,
    );

    // The first attempt and five rounds, the bound a retrying writer takes.
    expect(attempts).toBe(6);
    expect(staleRead.readinessCalls()).toBe(5);
    expect(failures).toEqual([staleRead.refusal]);
    expect(witness.instantiations()).toBe(7);

    // Retired, not wedged: a later owner starts the piece afresh.
    runtime.clearSealDestination();
    expect(await runtime.start(witness.cell)).toBe(true);
    await runtime.idle();
    await runtime.runner.idlePieceInstantiationSettlements();
    expect(witness.instantiations()).toBe(8);
  });

  it("reinstantiates a piece once per layer of documents its refusals claim absent", async () => {
    // A retry can read documents that only the previous round's catch-up
    // made readable, and find behind them documents it has not loaded. Each
    // refusal naming a document no earlier round loaded earns another
    // round.

    const witness = await stoppedWitnessPiece(
      "wave-piece-instantiate-absence-layers",
    );
    const layers = [
      witness.cell.getAsNormalizedFullLink().id,
      "of:wave-piece-instantiate-absence-second-layer",
    ];

    const { attempts, failures } = await startRefusingInstantiations(
      witness,
      (attempt) =>
        attempt <= layers.length ? absenceOf(layers[attempt - 1]) : undefined,
    );

    expect(failures).toEqual([]);
    expect(attempts).toBe(3);
    expect(witness.instantiations()).toBe(4);
    expect(witness.lastRunInstantiation()).toBe(4);
  });

  it("tears down when a refusal claims absent a document an earlier round loaded", async () => {
    // The first round's catch-up loaded the document, so a retry claiming
    // it absent again has reached no further layer, and another round would
    // read it the same way.

    const witness = await stoppedWitnessPiece(
      "wave-piece-instantiate-absence-repeated",
    );
    const repeated = absenceOf(witness.cell.getAsNormalizedFullLink().id);

    const { attempts, failures } = await startRefusingInstantiations(
      witness,
      (attempt) => attempt <= 2 ? repeated : undefined,
    );

    expect(attempts).toBe(2);
    expect(failures).toEqual([repeated]);
    expect(witness.instantiations()).toBe(3);
  });

  it("reinstantiates a piece again for a document of another space under an id an earlier round loaded", async () => {
    // A document is its space, scope and id together, so the same id in
    // another space names a document no earlier round loaded.

    const foreign = (await Identity.fromPassphrase(
      "wave piece instantiate absence foreign space",
    )).did() as MemorySpace;
    seedGenesisAcl(await server.engineForSpace(foreign), foreign);
    const witness = await stoppedWitnessPiece(
      "wave-piece-instantiate-absence-spaces",
    );
    const id = witness.cell.getAsNormalizedFullLink().id;
    const rounds = [absenceOf(id), absenceOf(id, foreign)];

    const { attempts, failures } = await startRefusingInstantiations(
      witness,
      (attempt) => rounds[attempt - 1],
    );

    expect(failures).toEqual([]);
    expect(attempts).toBe(3);
    expect(witness.instantiations()).toBe(4);
  });

  it("tears down once its rounds over documents claimed absent are spent", async () => {
    const witness = await stoppedWitnessPiece(
      "wave-piece-instantiate-absence-unbounded",
    );

    const { attempts, failures } = await startRefusingInstantiations(
      witness,
      (attempt) => absenceOf(`of:wave-piece-instantiate-absence-${attempt}`),
    );

    expect(attempts).toBe(6);
    expect(failures).toHaveLength(1);
  });

  it("declines a stale-read refusal the stopped piece no longer owns", async () => {
    const witness = await stoppedWitnessPiece(
      "wave-piece-instantiate-stale-read-stopped",
    );
    let pieceInstantiationSeals = 0;
    let readinessCalls = 0;
    const refusalRequested = Promise.withResolvers<void>();
    const heldRefusal = Promise.withResolvers<{ error: unknown }>();
    const staleRead = {
      name: "ConflictError" as const,
      message: "stale confirmed read: of:piece-start at seq 0 " +
        "conflicted with seq 1",
      readyToRetry: () => {
        readinessCalls += 1;
        return Promise.resolve();
      },
    };
    runtime.installSealDestination({
      seal: (tx) => {
        if (
          !waveRunContextOf(tx)?.actionId.startsWith("piece-instantiate/")
        ) {
          return tx.tx.commit().settled;
        }
        pieceInstantiationSeals += 1;
        if (pieceInstantiationSeals === 1) {
          refusalRequested.resolve();
          return heldRefusal.promise as never;
        }
        return tx.tx.commit().settled;
      },
    }, {
      runStamper: (tx, info) =>
        stampWaveRunContext(tx, {
          actionId: info.actionId,
          kind: info.kind,
        }),
    });

    expect(await runtime.start(witness.cell)).toBe(true);
    await refusalRequested.promise;

    // The stop lands while the instantiate commit is still in flight, so the
    // refusal arrives against a registration this attempt no longer owns.
    // Recovery declines: the stop keeps the key, and no readiness gate is
    // entered on behalf of retired nodes.
    runtime.runner.stop(witness.cell);
    heldRefusal.resolve({ error: staleRead as never });
    await runtime.runner.idlePieceInstantiationSettlements();

    expect(pieceInstantiationSeals).toBe(1);
    expect(readinessCalls).toBe(0);
    expect(witness.instantiations()).toBe(2);
  });

  it("tears down after an immediate non-stale instantiation refusal", async () => {
    const witness = await stoppedWitnessPiece(
      "wave-piece-instantiate-terminal-refusal",
    );
    const refusal = {
      name: "TransactionError" as const,
      message: "piece instantiate destination refused",
    };
    const failures: unknown[] = [];
    let refusals = 0;
    runtime.pieceStartCommitFailureObserver = ({ error }) => {
      failures.push(error);
    };
    runtime.installSealDestination({
      seal: (tx) => {
        if (
          waveRunContextOf(tx)?.actionId.startsWith("piece-instantiate/") &&
          refusals === 0
        ) {
          refusals += 1;
          return Promise.resolve({ error: refusal as never });
        }
        return tx.tx.commit().settled;
      },
    }, {
      runStamper: (tx, info) =>
        stampWaveRunContext(tx, {
          actionId: info.actionId,
          kind: info.kind,
        }),
    });

    expect(await runtime.start(witness.cell)).toBe(true);
    await runtime.runner.idlePieceInstantiationSettlements();
    expect(refusals).toBe(1);
    expect(failures).toContain(refusal);
    expect(witness.instantiations()).toBe(2);

    // A terminal refusal retires the exact outer registration, so a later
    // owner can start the piece afresh instead of finding a dead entry.
    runtime.clearSealDestination();
    expect(await runtime.start(witness.cell)).toBe(true);
    await runtime.idle();
    await runtime.runner.idlePieceInstantiationSettlements();
    expect(witness.instantiations()).toBe(3);
  });

  it("reinstantiates a piece once after its bookkeeping contribution is withdrawn, preserving the live registration and action", async () => {
    const witness = await stoppedWitnessPiece(
      "wave-piece-instantiate-recovery",
    );
    const { cell } = witness;
    const lease = await liveLease();
    const firstWave = newWave({ lease, basisSeq: 0 });
    const recoveryWave = newWave({ lease });
    const route = routePieceInstantiationWaves(firstWave);
    const failures: Array<{ actionId: string; error: unknown }> = [];
    runtime.pieceStartCommitFailureObserver = (failure) => {
      failures.push(failure);
    };

    expect(await runtime.start(cell)).toBe(true);
    await route.firstSeal;
    await runtime.idle();
    await route.idleSeals();
    route.useRecoveryWave(recoveryWave);

    // Every document the first wave wrote appears to have advanced, and a
    // whole-document rival write overlaps it. Bookkeeping cannot commute with
    // that shape, so the accumulator deterministically drops the complete
    // piece-instantiate contribution instead of relying on event-loop timing.
    const inner = newSink();
    const conflictSink = wholeDocumentConflictSink(inner);
    const firstOutcome = await firstWave.commitWave(conflictSink);
    await firstWave.settled();
    expect(
      firstOutcome.dispositions.some((disposition) =>
        disposition.kind === "dropped"
      ),
    ).toBe(true);

    // Settlement, not seal acceptance, triggers one fresh instantiation into
    // the next wave. Let its newly registered actions quiesce before closing
    // that wave, matching the serving loop's seal barrier.
    await route.recoverySeal;
    await runtime.idle();
    runtime.clearSealDestination();
    const recoveryOutcome = await recoveryWave.commitWave(inner);
    await recoveryWave.settled();
    await runtime.runner.idlePieceInstantiationSettlements();
    expect(recoveryOutcome.aborted).toBeUndefined();
    expect(route.recoverySeals()).toBe(1);
    expect(
      failures.filter((failure) =>
        failure.actionId.startsWith("piece-instantiate/")
      ),
      "a withdrawal the retry repaired is not a structure-load failure",
    ).toEqual([]);

    // The retry kept the original outer registration alive, and the action
    // belonging to its third raw-module instantiation ran.
    expect(witness.instantiations()).toBe(3);
    expect(witness.lastRunInstantiation()).toBe(3);
    await lease.release();
  });

  it("retries a dropped piece start only once the replica has taken the commit it was dropped over", async () => {
    // A rival writes the piece's result document while the start's wave is
    // open, so the wave drops the start. Its retry writes the result document
    // again, so it waits until the replica takes the rival's commit, which
    // this server sends only when it is told to.

    await connectToManualServer();

    const witness = await stoppedWitnessPiece("wave-piece-retry-waits");
    const lease = await liveLease();
    const firstWave = newWave({ lease });
    const route = routePieceInstantiationWaves(firstWave);
    const failures: Array<{ actionId: string; error: unknown }> = [];
    runtime.pieceStartCommitFailureObserver = (failure) => {
      failures.push(failure);
    };

    expect(await runtime.start(witness.cell)).toBe(true);
    await route.firstSeal;
    await runtime.idle();
    await route.idleSeals();

    // The server holds the rival's commit and sends it to the sessions
    // watching the document when it is told to.
    const resultId = witness.cell.getAsNormalizedFullLink().id;
    const stored = Engine.readState(engine, { id: resultId, scopeKey: "space" })
      ?.document;
    expect(stored).toBeDefined();
    Engine.applyCommit(engine, {
      sessionId: "rival-session",
      principal: "user:rival",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: resultId,
          value: { ...stored, value: { witness: 100 } },
        }],
      },
    });
    const recoveryWave = newWave({ lease });
    route.useRecoveryWave(recoveryWave);

    const firstOutcome = await firstWave.commitWave(newSink());
    await firstWave.settled();
    expect(firstOutcome.dispositions).toContainEqual({ kind: "dropped" });
    await storageManager.open(space).pullToServerHead?.();
    expect(route.recoverySeals()).toBe(0);
    expect(witness.instantiations()).toBe(2);

    server.markSpaceDirty(space, [toDirtyKey(resultId)]);
    await server.flushSessions([space]);
    await route.recoverySeal;
    await runtime.idle();
    runtime.clearSealDestination();
    const recoveryOutcome = await recoveryWave.commitWave(newSink());
    await recoveryWave.settled();
    await runtime.runner.idlePieceInstantiationSettlements();
    expect(recoveryOutcome.aborted).toBeUndefined();
    expect(route.recoverySeals()).toBe(1);
    expect(failures).toEqual([]);
    expect(witness.instantiations()).toBe(3);
    expect(witness.lastRunInstantiation()).toBe(3);
    await lease.release();
  });

  it("tears down after a second dropped piece-instantiation contribution instead of retrying again", async () => {
    const witness = await stoppedWitnessPiece(
      "wave-piece-instantiate-second-drop",
    );
    const lease = await liveLease();
    const firstWave = newWave({ lease, basisSeq: 0 });
    const recoveryWave = newWave({ lease, basisSeq: 0 });
    const route = routePieceInstantiationWaves(firstWave);
    const conflictSink = wholeDocumentConflictSink(newSink());

    expect(await runtime.start(witness.cell)).toBe(true);
    await route.firstSeal;
    await runtime.idle();
    await route.idleSeals();
    route.useRecoveryWave(recoveryWave);
    await firstWave.commitWave(conflictSink);
    await firstWave.settled();
    await route.recoverySeal;
    await runtime.idle();
    await recoveryWave.commitWave(conflictSink);
    await recoveryWave.settled();
    await runtime.runner.idlePieceInstantiationSettlements();

    // Initial materialization + losing start + its one retry. A loop would
    // instantiate a fourth graph after the recovery wave withdrew it.
    expect(witness.instantiations()).toBe(3);

    runtime.clearSealDestination();
    expect(await runtime.start(witness.cell)).toBe(true);
    await runtime.idle();
    await runtime.runner.idlePieceInstantiationSettlements();
    expect(witness.instantiations()).toBe(4);
    await lease.release();
  });

  it("surfaces a synchronous reinstantiation failure and tears down the registration", async () => {
    const witness = await stoppedWitnessPiece(
      "wave-piece-instantiate-retry-throws",
      { throwOnInstantiation: 3 },
    );
    const lease = await liveLease();
    const firstWave = newWave({ lease, basisSeq: 0 });
    const recoveryWave = newWave({ lease });
    const route = routePieceInstantiationWaves(firstWave);
    const failures: unknown[] = [];
    runtime.pieceStartCommitFailureObserver = ({ error }) => {
      failures.push(error);
    };

    expect(await runtime.start(witness.cell)).toBe(true);
    await route.firstSeal;
    await runtime.idle();
    await route.idleSeals();
    route.useRecoveryWave(recoveryWave);
    await firstWave.commitWave(wholeDocumentConflictSink(newSink()));
    await firstWave.settled();
    await runtime.runner.idlePieceInstantiationSettlements();

    expect(witness.instantiations()).toBe(3);
    expect(
      failures.some((error) =>
        error instanceof Error && error.message ===
          "witness instantiation 3 failed"
      ),
    ).toBe(true);
    expect(route.recoverySeals()).toBe(0);

    // The failed retry retired the exact outer registration, so an ordinary
    // later start can instantiate it afresh instead of finding a dead entry.
    runtime.clearSealDestination();
    recoveryWave.abandon("test cleanup");
    expect(await runtime.start(witness.cell)).toBe(true);
    await runtime.idle();
    await runtime.runner.idlePieceInstantiationSettlements();
    expect(witness.instantiations()).toBe(4);
    await lease.release();
  });

  it("surfaces a rejected piece-instantiation commit and tears down the registration", async () => {
    const witness = await stoppedWitnessPiece(
      "wave-piece-instantiate-commit-rejects",
    );
    const rejection = new Error("piece instantiate destination rejected");
    const failures: unknown[] = [];
    let rejections = 0;
    runtime.pieceStartCommitFailureObserver = ({ error }) => {
      failures.push(error);
    };
    runtime.installSealDestination({
      seal: (tx) => {
        if (
          waveRunContextOf(tx)?.actionId.startsWith("piece-instantiate/")
        ) {
          rejections += 1;
          return Promise.reject(rejection);
        }
        return tx.tx.commit().settled;
      },
    }, {
      runStamper: (tx, info) =>
        stampWaveRunContext(tx, {
          actionId: info.actionId,
          kind: info.kind,
        }),
    });

    expect(await runtime.start(witness.cell)).toBe(true);
    await runtime.runner.idlePieceInstantiationSettlements();
    expect(rejections).toBe(1);
    expect(failures).toContain(rejection);

    // Promise rejection takes the same exact-registration teardown path as a
    // refused Result, so the next owner can start the piece normally.
    runtime.clearSealDestination();
    expect(await runtime.start(witness.cell)).toBe(true);
    await runtime.idle();
    await runtime.runner.idlePieceInstantiationSettlements();
    expect(witness.instantiations()).toBe(3);
  });

  it("aborts held retry readiness when the piece stops and does not revive it", async () => {
    const { cell } = await stoppedWitnessPiece(
      "wave-piece-instantiate-stop",
    );
    const lease = await liveLease();
    const firstWave = newWave({ lease, basisSeq: 0 });
    const recoveryWave = newWave({ lease });
    const route = routePieceInstantiationWaves(firstWave);
    const readinessEntered = Promise.withResolvers<void>();
    const heldReadiness = Promise.withResolvers<void>();
    // Park the recovery inside the readiness gate. The withdrawal error the
    // wave mints carries no `readyToRetry`, so one is threaded onto it here
    // and the real gate still races it against the teardown signal — which
    // is the behavior under test.
    const originalReadiness = runtime.awaitCommitRetryReadiness.bind(runtime);
    runtime.awaitCommitRetryReadiness = ((
      error: unknown,
      signal?: AbortSignal,
    ) => {
      (error as { readyToRetry?: () => Promise<void> }).readyToRetry = () => {
        readinessEntered.resolve();
        return heldReadiness.promise;
      };
      return originalReadiness(error, signal);
    }) as typeof runtime.awaitCommitRetryReadiness;

    expect(await runtime.start(cell)).toBe(true);
    await route.firstSeal;
    await runtime.idle();
    await route.idleSeals();
    route.useRecoveryWave(recoveryWave);
    await firstWave.commitWave(wholeDocumentConflictSink(newSink()));
    await firstWave.settled();
    await readinessEntered.promise;

    // The settlement is parked inside readyToRetry(), not merely waiting for
    // its post-readiness exact-registration guard. Stopping must abort that
    // wait so fire-and-forget settlement can quiesce without releasing it.
    runtime.runner.stop(cell);
    await runtime.runner.idlePieceInstantiationSettlements();

    expect(route.recoverySeals()).toBe(0);
    runtime.clearSealDestination();
    recoveryWave.abandon("test cleanup");
    heldReadiness.resolve();
    await lease.release();
  });

  it("does not retry an abandoned piece-instantiation wave in place", async () => {
    const witness = await stoppedWitnessPiece(
      "wave-piece-instantiate-abandon",
    );
    const lease = await liveLease();
    const firstWave = newWave({ lease });
    const recoveryWave = newWave({ lease });
    const route = routePieceInstantiationWaves(firstWave);
    const failures: unknown[] = [];
    runtime.pieceStartCommitFailureObserver = ({ error }) => {
      failures.push(error);
    };

    expect(await runtime.start(witness.cell)).toBe(true);
    await route.firstSeal;
    await runtime.idle();
    await route.idleSeals();
    route.useRecoveryWave(recoveryWave);
    firstWave.abandon("whole-wave lifecycle recovery owns this case");
    await firstWave.settled();
    await runtime.runner.idlePieceInstantiationSettlements();

    expect(route.recoverySeals()).toBe(0);
    expect(witness.instantiations()).toBe(2);
    // Explicit wave abandonment is clean enclosing-lifecycle teardown: it
    // remains visible as a warning, but does not tick the failure observer.
    expect(failures).toEqual([]);

    // The non-retryable withdrawal removed the dead registration, so an
    // ordinary later start can rebuild it through its owning lifecycle.
    runtime.clearSealDestination();
    expect(await runtime.start(witness.cell)).toBe(true);
    await runtime.idle();
    await runtime.runner.idlePieceInstantiationSettlements();
    expect(witness.instantiations()).toBe(3);
    recoveryWave.abandon("test cleanup");
    await lease.release();
  });
});

describe("stage F fix round: foreign-batch settle sequences and shallow reads", () => {
  let server: MemoryV2Server.Server;
  let storageManager: EmulatedStorageManager;
  let runtime: Runtime;
  let engine: Engine.Engine;

  beforeEach(async () => {
    server = newSharedServer();
    storageManager = EmulatedStorageManager.connectTo(server, {
      as: signer,
    });
    runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager,
      experimental: { serverExecution: true },
    });
    engine = await server.engineForSpace(space);
  });

  afterEach(async () => {
    await runtime.dispose();
    await storageManager.close();
    await server.close();
  });

  it("waveSettlementOf: a sealed tx's settlement resolves ok on the wave commit and error on withdrawal (the durable-acceptance primitive the pattern swap gates on — thread r3731191444)", async () => {
    const holder = executionLeaseHolder(`service:${space}`);
    const cycle = new ExecutionLeaseCycle({
      leases: engine.executionLeases,
      space,
      holder,
    });
    if (!await cycle.acquire()) throw new Error("test lease acquire failed");

    // Committed arm.
    const wave1 = new WaveAccumulator({
      space,
      basisSeq: Engine.serverSeq(engine),
      scopeKeyIdentity: {
        principal: signer.did(),
        sessionId: "settlement-session",
      },
      replicaFor: (s) => storageManager.open(s).replica,
      lease: cycle,
    });
    runtime.installSealDestination(wave1);
    const doc1 = runtime.getCell<{ n: number }>(
      space,
      "settlement-committed",
      undefined,
    );
    const tx1 = runtime.edit();
    stampWaveRunContext(tx1, {
      actionId: "settlement-probe/committed",
      kind: "bookkeeping",
    });
    doc1.withTx(tx1).set({ n: 1 });
    expect((await tx1.commit().settled).error).toBeUndefined();
    const settlement1 = waveSettlementOf(tx1);
    expect(settlement1).toBeDefined();
    runtime.clearSealDestination();
    const sink = new EngineWaveCommitSink({
      engineFor: () => engine,
      sessionId: holder,
    });
    const outcome1 = await wave1.commitWave(sink);
    await wave1.settled();
    expect(outcome1.dispositions).toEqual([{ kind: "committed" }]);
    expect((await settlement1!).error).toBeUndefined();

    // Withdrawn arm: an abandoned wave withdraws the sealed setup — the
    // settlement resolves with an error, and a swap gated on it keeps
    // the OLD graph.
    const wave2 = new WaveAccumulator({
      space,
      basisSeq: Engine.serverSeq(engine),
      scopeKeyIdentity: {
        principal: signer.did(),
        sessionId: "settlement-session-2",
      },
      replicaFor: (s) => storageManager.open(s).replica,
      lease: cycle,
    });
    runtime.installSealDestination(wave2);
    const doc2 = runtime.getCell<{ n: number }>(
      space,
      "settlement-withdrawn",
      undefined,
    );
    const tx2 = runtime.edit();
    stampWaveRunContext(tx2, {
      actionId: "settlement-probe/withdrawn",
      kind: "bookkeeping",
    });
    doc2.withTx(tx2).set({ n: 2 });
    expect((await tx2.commit().settled).error).toBeUndefined();
    const settlement2 = waveSettlementOf(tx2);
    expect(settlement2).toBeDefined();
    runtime.clearSealDestination();
    wave2.abandon("test-induced abort");
    await wave2.settled();
    const settled2 = await settlement2!;
    expect(settled2.error).toBeDefined();
    expect(
      (settled2.error as { waveWithdrawalCause?: unknown })
        .waveWithdrawalCause,
    ).toBe("wave-abandoned");

    // A tx that never sealed into a wave has no settlement (the OFF
    // arm's discriminator).
    const tx3 = runtime.edit();
    const doc3 = runtime.getCell<{ n: number }>(
      space,
      "settlement-off-arm",
      undefined,
    );
    doc3.withTx(tx3).set({ n: 3 });
    expect((await tx3.commit().settled).error).toBeUndefined();
    expect(waveSettlementOf(tx3)).toBeUndefined();
  });

  it("resolves each foreign contribution with ITS OWN batch's accepted seq — two delegated identities provisioning one space never share a promotion seq (thread r3731191406)", async () => {
    const foreignSigner = await Identity.fromPassphrase(
      "wave foreign-seq space",
    );
    const foreign = foreignSigner.did() as MemorySpace;

    // Capture the verdict promise each seal hands the replica: the
    // promotion seq each sealed space contribution RESOLVES with is
    // exactly what feeds replica heads and later conflict decisions.
    const sealedVerdicts: Array<{
      space: MemorySpace;
      verdict: Promise<{ committed?: { seq: number } }>;
    }> = [];
    const wave = new WaveAccumulator({
      space,
      basisSeq: Engine.serverSeq(engine),
      scopeKeyIdentity: {
        principal: signer.did(),
        sessionId: "wave-foreign-seq-session",
      },
      // §2b Phase-5 machinery under test (see newWave's posture note,
      // including the allow-all authority probe).
      foreignWrites: "accept",
      foreignWriteGrant: () => true,
      replicaFor: (s) => {
        const real = storageManager.open(s).replica;
        return new Proxy(real, {
          get(target, prop, receiver) {
            if (prop === "sealNative") {
              const sealNative = Reflect.get(target, prop, receiver) as (
                ...args: unknown[]
              ) => unknown;
              if (typeof sealNative !== "function") return sealNative;
              return (...args: unknown[]) => {
                sealedVerdicts.push({
                  space: s,
                  verdict: args[2] as Promise<{ committed?: { seq: number } }>,
                });
                return sealNative.apply(target, args);
              };
            }
            const value = Reflect.get(target, prop, receiver);
            return typeof value === "function" ? value.bind(target) : value;
          },
        });
      },
    });
    runtime.installSealDestination(wave);

    const foreignDocA = runtime.getCell<{ value: number }>(
      foreign,
      "foreign-seq-a",
      undefined,
    );
    const foreignDocB = runtime.getCell<{ value: number }>(
      foreign,
      "foreign-seq-b",
      undefined,
    );
    const homeA = runtime.getCell<{ value: number }>(
      space,
      "foreign-seq-home-a",
      undefined,
    );
    const homeB = runtime.getCell<{ value: number }>(
      space,
      "foreign-seq-home-b",
      undefined,
    );

    // Two event-handler contributions provisioning the SAME foreign
    // space under DIFFERENT delegated identities: protocol.md §2b groups
    // them into two batches (one per acting identity), each accepted
    // with its own store seq.
    const tx1 = runtime.edit();
    stampWaveRunContext(tx1, {
      actionId: "provision-as-alice",
      kind: "event-handler",
      eventId: "e-alice",
      acting: { user: "did:key:alice", session: "sess-a" },
      capabilityRef: "cap:grant-alice",
    });
    tx1.enableMultiSpaceWrites?.([foreign, space]);
    foreignDocA.withTx(tx1).set({ value: 1 });
    homeA.withTx(tx1).set({ value: 1 });
    expect((await tx1.commit().settled).error).toBeUndefined();

    const tx2 = runtime.edit();
    stampWaveRunContext(tx2, {
      actionId: "provision-as-bob",
      kind: "event-handler",
      eventId: "e-bob",
      acting: { user: "did:key:bob", session: "sess-b" },
      capabilityRef: "cap:grant-bob",
    });
    tx2.enableMultiSpaceWrites?.([foreign, space]);
    foreignDocB.withTx(tx2).set({ value: 2 });
    homeB.withTx(tx2).set({ value: 2 });
    expect((await tx2.commit().settled).error).toBeUndefined();

    runtime.clearSealDestination();

    // A stub sink accepting every batch with a DISTINCT seq, recording
    // which batch got which.
    let nextSeq = 100;
    const batchSeqs: Array<{
      space: MemorySpace;
      home: boolean;
      delegated?: { actingPrincipal: string };
      seq: number;
    }> = [];
    const sink: WaveCommitSink = {
      currentHeads: (_space, docs) =>
        Promise.resolve(
          new Map(docs.map((doc) => [
            `${doc.id} ${doc.scopeKey}`,
            0,
          ])),
        ),
      concurrentWritePaths: () => Promise.resolve([]),
      commitWave: (batch) => {
        nextSeq += 1;
        batchSeqs.push({
          space: batch.space,
          home: batch.home,
          ...(batch.delegated === undefined ? {} : {
            delegated: { actingPrincipal: batch.delegated.actingPrincipal },
          }),
          seq: nextSeq,
        });
        return Promise.resolve({ ok: { seq: nextSeq } });
      },
    };

    const outcome = await wave.commitWave(sink);
    await wave.settled();
    expect(outcome.aborted).toBeUndefined();
    expect(outcome.dispositions).toEqual([
      { kind: "committed" },
      { kind: "committed" },
    ]);

    // Two foreign batches (one per delegated identity) + one home batch,
    // each accepted at its own seq.
    const foreignBatches = batchSeqs.filter((batch) => !batch.home);
    expect(foreignBatches.length).toBe(2);
    const seqByActor = new Map(
      foreignBatches.map(
        (batch) => [batch.delegated?.actingPrincipal, batch.seq] as const,
      ),
    );

    // THE PIN: each contribution's foreign space resolves with the seq
    // of the batch ITS ops rode — alice's with alice's batch seq, bob's
    // with bob's — never the last-committed batch's seq for both.
    const foreignVerdicts = sealedVerdicts.filter(
      (entry) => entry.space === foreign,
    );
    expect(foreignVerdicts.length).toBe(2);
    const verdictA = await foreignVerdicts[0].verdict;
    const verdictB = await foreignVerdicts[1].verdict;
    expect(verdictA.committed?.seq).toBe(seqByActor.get("did:key:alice"));
    expect(verdictB.committed?.seq).toBe(seqByActor.get("did:key:bob"));
  });

  it("a NON-RECURSIVE read in a read-only space still folds the reader into the withdrawal (shallowReads ride the seal handoff — thread r3731191403)", async () => {
    const foreignSigner = await Identity.fromPassphrase(
      "wave shallow-read space",
    );
    const foreign = foreignSigner.did() as MemorySpace;
    const foreignEngine = await server.engineForSpace(foreign);
    const holder = executionLeaseHolder(`service:${space}`);
    const cycle = new ExecutionLeaseCycle({
      leases: engine.executionLeases,
      space,
      holder,
    });
    if (!await cycle.acquire()) throw new Error("test lease acquire failed");
    const engines = new Map<MemorySpace, Engine.Engine>([
      [space, engine],
      [foreign, foreignEngine],
    ]);
    const wave = new WaveAccumulator({
      space,
      basisSeq: Engine.serverSeq(engine),
      scopeKeyIdentity: {
        principal: signer.did(),
        sessionId: "wave-shallow-session",
      },
      // §2b Phase-5 machinery under test (see newWave's posture note,
      // including the allow-all authority probe).
      foreignWrites: "accept",
      foreignWriteGrant: () => true,
      replicaFor: (s) => storageManager.open(s).replica,
      lease: cycle,
    });
    runtime.installSealDestination(wave);

    const foreignDoc = runtime.getCell<{ value: number }>(
      foreign,
      "wave-shallow-foreign-input",
      undefined,
    );
    const homeIn = runtime.getCell<{ value: number }>(
      space,
      "wave-shallow-home-in",
      undefined,
    );
    const homeOut = runtime.getCell<{ value: number }>(
      space,
      "wave-shallow-home-out",
      undefined,
    );

    // Contribution 0: an event handler WRITES the foreign doc and a home
    // doc (as in the recursive-read variant above).
    const tx1 = runtime.edit();
    stampWaveRunContext(tx1, {
      actionId: "shallow-write-foreign",
      kind: "event-handler",
      eventId: "e-shallow-fw",
      acting: { user: "did:key:alice", session: "sess-1" },
      capabilityRef: "cap:test-grant",
    });
    tx1.enableMultiSpaceWrites?.([foreign, space]);
    foreignDoc.withTx(tx1).set({ value: 5 });
    homeIn.withTx(tx1).set({ value: 5 });
    expect((await tx1.commit().settled).error).toBeUndefined();

    // Contribution 1: a derivation SHALLOW-reads the foreign doc — a
    // nonRecursive shape probe, exactly what the query proxies record
    // for container-shape reads — and writes home. The read set of a
    // read-only space must include these: a derived write based on a
    // withdrawn shallow read is as blind as one based on a deep read.
    const tx2 = runtime.edit();
    stampWaveRunContext(tx2, {
      actionId: "derive-from-shallow-foreign",
      kind: "derivation",
    });
    tx2.readValueOrThrow(foreignDoc.getAsNormalizedFullLink(), {
      nonRecursive: true,
    });
    homeOut.withTx(tx2).set({ value: 1 });
    expect((await tx2.commit().settled).error).toBeUndefined();

    // A rival authored commit moves homeIn's head past the basis, which
    // REQUEUES contribution 0 — its foreign write withdraws with it.
    const homeInLink = homeIn.getAsNormalizedFullLink();
    Engine.applyCommit(engine, {
      sessionId: "rival-session",
      principal: "user:rival",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: homeInLink.id,
          value: { value: { value: 99 } },
        }],
      },
    });

    runtime.clearSealDestination();
    const sink = new EngineWaveCommitSink({
      engineFor: (s) => engines.get(s)!,
      sessionId: holder,
    });
    const outcome = await wave.commitWave(sink);
    await wave.settled();

    expect(outcome.requeuedEventIds).toEqual(["e-shallow-fw"]);
    expect(outcome.dispositions[0]).toEqual({ kind: "requeued" });
    // The SHALLOW reader of the withdrawn foreign write drops with it —
    // omitting shallowReads from the handoff would commit it blind.
    expect(outcome.dispositions[1]).toEqual({ kind: "dropped" });
    const outLink = homeOut.getAsNormalizedFullLink();
    expect(
      Engine.selectDocHead(engine, { id: outLink.id, scopeKey: "space" }),
    ).toBe(0);
  });
});
