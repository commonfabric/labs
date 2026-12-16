// The transaction's side of a materialized read's instant.
//
// A read resolving against an earlier epoch describes a different moment than
// the transaction's caches do, so those caches stand aside for it. And a
// wrapper answers for the instant exactly as the transaction it wraps does,
// which is what keeps a read taken through `Cell.sample()` describing the same
// moment as one taken directly.

import { expect } from "@std/expect";
import { taggedHashStringOf } from "@commonfabric/data-model";
import { Identity } from "@commonfabric/identity";
import type { MemorySpace, URI } from "@commonfabric/memory/interface";
import { StorageManager } from "@commonfabric/runner/storage/cache.deno";
import { getLoggerCountsBreakdown } from "@commonfabric/logger";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { Runtime } from "../src/runtime.ts";
import {
  createNonReactiveTransaction,
  type ExtendedStorageTransaction,
  runBeforeAbort,
  TransactionWrapper,
} from "../src/storage/extended-storage-transaction.ts";
import type {
  IExtendedStorageTransaction,
  TransactionWriteDetail,
} from "../src/storage/interface.ts";
import { createTransactionCommitReceipt } from "../src/storage/commit-receipt.ts";
import {
  ignoreReadForScheduling,
  markReadAsAttemptedWrite,
} from "../src/storage/reactivity-log.ts";
import { CFC_GRANT_ID_PREFIX } from "../src/cfc/grants.ts";
import { RuntimeOwnedStores } from "../src/cfc/runtime-owned-stores.ts";
import {
  CFC_STRUCTURAL_PROVENANCE_PIECE_SETUP_STORE,
  CFC_STRUCTURAL_PROVENANCE_RUNTIME_OWNED_STORE,
  CFC_STRUCTURAL_PROVENANCE_UNDECLARABLE_STORE,
  type PostCommitSideEffect,
  runtimeWritePolicyAuthorization,
} from "../src/cfc/types.ts";
import type { JSONSchema } from "../src/builder/types.ts";
import { refuseAtCommitBoundary } from "./refused-commit.ts";

const signer = await Identity.fromPassphrase("extended-storage-transaction");
const space = signer.did();

const SCHEMA = {
  type: "object",
  properties: { title: { type: "string" } },
} as const satisfies JSONSchema;

describe("extended-storage-transaction", () => {
  let storageManager: ReturnType<typeof StorageManager.emulate>;
  let runtime: Runtime;

  beforeEach(() => {
    storageManager = StorageManager.emulate({ as: signer });
    runtime = new Runtime({ apiUrl: new URL(import.meta.url), storageManager });
  });
  afterEach(async () => {
    await runtime?.dispose();
    await storageManager?.close();
  });

  const seeded = async (cause: string) => {
    const write = runtime.edit();
    runtime.getCell(space, cause, undefined, write).set({ title: "before" });
    await write.commit().settled;
    const tx = runtime.edit();
    tx.markLazyMaterialize(true);
    return { tx, cell: runtime.getCell(space, cause, SCHEMA, tx) };
  };

  describe("runBeforeAbort()", () => {
    it("runs the callback first in an abort", () => {
      const tx = runtime.edit();
      const seen: string[] = [];
      runBeforeAbort(tx, () => seen.push(tx.status().status));
      tx.abort();
      expect(seen).toEqual(["ready"]);
    });

    it("drops the callback once the transaction commits", async () => {
      const tx = runtime.edit();
      let calls = 0;
      runBeforeAbort(tx, () => {
        calls += 1;
      });
      expect((await tx.commit().settled).error).toBeUndefined();
      tx.abort();

      expect(calls).toBe(0);
    });
  });

  describe("content-addressed document staging", () => {
    const code = "export const staged = 1;";
    const codeId = `cid:${taggedHashStringOf(code)}`;
    const stagedIds = (tx: IExtendedStorageTransaction): string[] =>
      [...(tx.getWriteDetails?.(space) ?? [])].map((write) => write.address.id);

    it("stages a document once however often a transaction asks", () => {
      const tx = runtime.edit();
      expect(tx.stageContentAddressedDocument(space, code)).toBe(codeId);
      expect(tx.stageContentAddressedDocument(space, code)).toBe(codeId);
      expect(stagedIds(tx).filter((id) => id === codeId)).toHaveLength(1);
      tx.abort?.();
    });

    it("names a document by the general content hash of any value", () => {
      const value = { kind: "blob", bytes: [1, 2, 3] };
      const tx = runtime.edit();
      expect(tx.stageContentAddressedDocument(space, value)).toBe(
        `cid:${taggedHashStringOf(value)}`,
      );
      tx.abort?.();
    });

    it("elides a document the server already holds, whatever its value", async () => {
      // A string, an array, and a number: the elision re-hashes the confirmed
      // value, so it must recognize every kind of value the seam stages.
      const values = [code, [1, "two", { three: 3 }], 42];
      const ids = values.map((value) => `cid:${taggedHashStringOf(value)}`);
      const install = runtime.edit();
      for (const value of values) {
        install.stageContentAddressedDocument(space, value);
      }
      expect((await install.commit().settled).error).toBeUndefined();
      await storageManager.synced();

      const tx = runtime.edit();
      values.forEach((value, index) => {
        expect(tx.stageContentAddressedDocument(space, value)).toBe(
          ids[index],
        );
      });
      for (const id of ids) expect(stagedIds(tx)).not.toContain(id);
      tx.abort?.();
    });

    it("stages through a wrapping transaction into the one it wraps", () => {
      const tx = runtime.edit();
      const wrapped = createNonReactiveTransaction(tx);
      expect(wrapped.stageContentAddressedDocument(space, code)).toBe(codeId);
      expect(stagedIds(tx)).toContain(codeId);
      tx.abort?.();
    });
  });

  describe("ambient read metadata", () => {
    // A read carrying `ignoreReadForScheduling` stays out of the reactivity
    // log's reads, and one also carrying `markReadAsAttemptedWrite` lands in
    // its attempted writes, which is what shows the metadata a read carried.

    const logged = async (
      cause: string,
      readWithin: (tx: IExtendedStorageTransaction, read: () => void) => void,
    ) => {
      const { tx, cell } = await seeded(cause);
      try {
        const link = cell.getAsNormalizedFullLink();
        readWithin(tx, () => tx.readValueOrThrow(link));
        const log = tx.getReactivityLog();
        const named = ({ id }: { id: string }) => id === link.id;
        return {
          reads: log.reads.filter(named).length,
          attemptedWrites: (log.attemptedWrites ?? []).filter(named).length,
        };
      } finally {
        tx.abort("done");
      }
    };

    it("applies to a read inside the function and not to one after it", async () => {
      expect(
        await logged("ambient-inside", (tx, read) => {
          tx.runWithAmbientReadMeta(ignoreReadForScheduling, read);
        }),
      ).toEqual({ reads: 0, attemptedWrites: 0 });
      expect(
        await logged("ambient-after", (tx, read) => {
          tx.runWithAmbientReadMeta(ignoreReadForScheduling, () => {});
          read();
        }),
      ).toEqual({ reads: 1, attemptedWrites: 0 });
    });

    it("applies to no read after the function throws", async () => {
      const failure = new Error("inside");
      expect(
        await logged("ambient-after-throw", (tx, read) => {
          expect(() =>
            tx.runWithAmbientReadMeta(ignoreReadForScheduling, () => {
              throw failure;
            })
          ).toThrow(failure);
          read();
        }),
      ).toEqual({ reads: 1, attemptedWrites: 0 });
    });

    it("gives a read in a nested scope the metadata of both scopes", async () => {
      expect(
        await logged("ambient-nested", (tx, read) => {
          tx.runWithAmbientReadMeta(ignoreReadForScheduling, () => {
            tx.runWithAmbientReadMeta(markReadAsAttemptedWrite, read);
          });
        }),
      ).toEqual({ reads: 0, attemptedWrites: 1 });
    });

    it("gives a read after a nested scope the enclosing scope's metadata alone", async () => {
      expect(
        await logged("ambient-after-nested", (tx, read) => {
          tx.runWithAmbientReadMeta(ignoreReadForScheduling, () => {
            tx.runWithAmbientReadMeta(markReadAsAttemptedWrite, () => {});
            read();
          });
        }),
      ).toEqual({ reads: 0, attemptedWrites: 0 });
    });

    it("applies from `enterAmbientReadMeta()` until its scope is disposed", async () => {
      expect(
        await logged("ambient-entered", (tx, read) => {
          const scope = tx.enterAmbientReadMeta(ignoreReadForScheduling);
          read();
          scope[Symbol.dispose]();
        }),
      ).toEqual({ reads: 0, attemptedWrites: 0 });
      expect(
        await logged("ambient-disposed", (tx, read) => {
          tx.enterAmbientReadMeta(ignoreReadForScheduling)[Symbol.dispose]();
          read();
        }),
      ).toEqual({ reads: 1, attemptedWrites: 0 });
    });

    it("gives a read in a nested `enterAmbientReadMeta()` scope the metadata of both scopes", async () => {
      expect(
        await logged("ambient-entered-nested", (tx, read) => {
          const outer = tx.enterAmbientReadMeta(ignoreReadForScheduling);
          const inner = tx.enterAmbientReadMeta(markReadAsAttemptedWrite);
          read();
          inner[Symbol.dispose]();
          read();
          outer[Symbol.dispose]();
        }),
      ).toEqual({ reads: 0, attemptedWrites: 1 });
    });
  });

  describe("the read-result cache across a batch write", () => {
    it("keeps its entries across a batch holding no writes", () => {
      const tx = runtime.edit();
      tx.setCachedReadResult!("key", "variant", 1);

      tx.writeValuesOrThrow!([]);

      expect(tx.getCachedReadResult!("key", "variant")).toEqual({ value: 1 });
      tx.abort("done");
    });

    it("drops its entries once a batch writes", async () => {
      const { tx, cell } = await seeded("batch-write-drops-cache");
      tx.setCachedReadResult!("key", "variant", 1);

      tx.writeValuesOrThrow!([{
        address: cell.getAsNormalizedFullLink(),
        value: { value: 1 },
      }]);

      expect(tx.getCachedReadResult!("key", "variant")).toBeUndefined();
      tx.abort("done");
    });
  });

  describe("the read-result cache under an epoch", () => {
    it("serves nothing while a read resolves against an earlier epoch", () => {
      const tx = runtime.edit();
      // Optional on the interface, and the behavior under test is what it
      // does, so a transaction without it has nothing to say.
      expect(typeof tx.getCachedReadResult).toBe("function");
      tx.setCachedReadResult!("key", "variant", 1);
      expect(tx.getCachedReadResult!("key", "variant")).toEqual({ value: 1 });

      const previous = tx.enterReadEpoch(0);
      expect(tx.getCachedReadResult!("key", "variant")).toBeUndefined();
      tx.exitReadEpoch(previous);

      expect(tx.getCachedReadResult!("key", "variant")).toEqual({ value: 1 });
      tx.abort("done");
    });

    it("keeps nothing taken while a read resolves against an earlier epoch", () => {
      const tx = runtime.edit();

      const previous = tx.enterReadEpoch(0);
      tx.setCachedReadResult!("key", "variant", 2);
      tx.exitReadEpoch(previous);

      // Had it been kept, this would answer with the value taken under the
      // epoch — a materialized read's value served to a current one.
      expect(tx.getCachedReadResult!("key", "variant")).toBeUndefined();
      tx.abort("done");
    });
  });

  describe("commit on a transaction that is no longer open", () => {
    // A second commit reports the transaction's terminal state as its result.
    // It runs none of the commit-path work: the CFC relevance probes read
    // stored metadata through the transaction, which admits no reads once its
    // commit is in flight, settled, or aborted. The underlying transaction
    // holds a single commit verdict, which stays with the commit that is
    // running.

    it("returns the completion error while the first commit is in flight", async () => {
      const tx = runtime.edit();
      runtime.getCell(space, "double-commit", undefined, tx).set({
        title: "once",
      });
      const flushed: string[] = [];
      const verdicts: string[] = [];
      const settlements: string[] = [];
      tx.enqueuePostCommitEffect({
        id: "double-commit-effect",
        kind: "test",
        flush: () => {
          flushed.push("flushed");
        },
      });
      tx.addVerdictCallback((_tx, result) => {
        verdicts.push(result.error ? result.error.name : "ok");
      });
      tx.addCommitCallback((_tx, result) => {
        settlements.push(result.error ? result.error.name : "ok");
      });

      const first = tx.commit().settled;
      expect(tx.status().status).toBe("pending");
      const second = await tx.commit().settled;
      expect(second.error?.name).toBe("StorageTransactionCompleteError");

      expect((await first).error).toBeUndefined();
      await tx.postCommitEffectsSettled();
      expect(verdicts).toEqual(["ok"]);
      expect(settlements).toEqual(["ok"]);
      expect(flushed).toEqual(["flushed"]);
    });

    it("returns the completion error after the first commit settled", async () => {
      const tx = runtime.edit();
      runtime.getCell(space, "double-commit-settled", undefined, tx).set({
        title: "once",
      });
      expect((await tx.commit().settled).error).toBeUndefined();
      const second = await tx.commit().settled;
      expect(second.error?.name).toBe("StorageTransactionCompleteError");
    });

    it("returns the abort reason after the transaction was aborted", async () => {
      const tx = runtime.edit();
      runtime.getCell(space, "commit-after-abort", undefined, tx).set({
        title: "once",
      });
      tx.abort("done with this one");
      const result = await tx.commit().settled;
      expect(result.error?.name).toBe("StorageTransactionAborted");
    });

    describe("with flow labels persisted", () => {
      // The flow-labels probe is what reads stored metadata, and it runs only
      // with the dial on, which the shared runtime leaves off. An aborted
      // transaction keeps its read and write activity so the scheduler can
      // rebuild the action's dependencies, so the probe has work to walk
      // there; a settled one does not.
      beforeEach(async () => {
        await runtime.dispose();
        await storageManager.close();
        storageManager = StorageManager.emulate({ as: signer });
        runtime = new Runtime({
          apiUrl: new URL(import.meta.url),
          storageManager,
          cfcFlowLabels: "persist",
        });
      });

      it("returns the completion error while the first commit is in flight", async () => {
        const tx = runtime.edit();
        runtime.getCell(space, "labeled-double-commit", undefined, tx).set({
          title: "once",
        });
        const first = tx.commit().settled;
        const second = await tx.commit().settled;
        expect(second.error?.name).toBe("StorageTransactionCompleteError");
        expect((await first).error).toBeUndefined();
      });

      it("returns the abort reason after the transaction was aborted", async () => {
        const tx = runtime.edit();
        runtime.getCell(space, "labeled-commit-after-abort", undefined, tx)
          .set({ title: "once" });
        tx.abort("done with this one");
        const result = await tx.commit().settled;
        expect(result.error?.name).toBe("StorageTransactionAborted");
      });
    });
  });

  describe("the records preparation consumed, once the transaction settles", () => {
    // Preparation verifies the write-policy inputs, dereference traces and
    // trigger reads a transaction recorded, and a post-commit effect's
    // release check reads the prepared inputs when the effect flushes.
    // Nothing reads them once the transaction has settled and its effects
    // have flushed, and a settled transaction that stays reachable, from the
    // piece its start ran in for one, would otherwise keep every record.

    const input = {
      kind: "custom",
      name: "released",
      value: { note: "recorded before the commit" },
    } as const;
    const trace = {
      source: { space, id: "of:released", scope: "space", path: ["link"] },
      target: { space, id: "of:linked", scope: "space", path: [] },
      kind: "value",
    } as const;

    /**
     * Stages a write with one recorded input and one dereference trace, and
     * `effect` enqueued, then prepares the transaction.
     */
    const staged = (
      of: Runtime,
      effect?: (committed: IExtendedStorageTransaction) => void,
    ) => {
      const tx = of.edit();
      of.getCell(space, "released", undefined, tx).set({ title: "once" });
      tx.recordCfcWritePolicyInput(input);
      tx.recordCfcDereferenceTrace(trace);
      if (effect !== undefined) {
        tx.enqueuePostCommitEffect({
          id: "released-effect",
          kind: "test",
          flush: effect,
        });
      }
      expect(tx.prepareCfc()).not.toBe("");
      expect(tx.getCfcState().writePolicyInputs).toHaveLength(1);
      expect(tx.getCfcState().dereferenceTraces).toHaveLength(1);
      return tx;
    };

    it("releases them once the commit settles", async () => {
      const tx = staged(runtime);

      expect((await tx.commit().settled).error).toBeUndefined();

      const state = tx.getCfcState();
      expect(state.prepare.status).toBe("unprepared");
      expect(state.writePolicyInputs).toEqual([]);
      expect(state.writePolicyInputIdentities.size).toBe(0);
      expect(state.dereferenceTraces).toEqual([]);
    });

    it("releases them when the transaction aborts", () => {
      const tx = staged(runtime);

      tx.abort("released");

      const state = tx.getCfcState();
      expect(state.prepare.status).toBe("unprepared");
      expect(state.writePolicyInputs).toEqual([]);
      expect(state.writePolicyInputIdentities.size).toBe(0);
      expect(state.dereferenceTraces).toEqual([]);
    });

    it("releases them, keeping the refusal's reasons, when the commit is refused before storage", async () => {
      const tx = runtime.edit();
      refuseAtCommitBoundary(tx, space, "the refused commit settles");
      tx.recordCfcWritePolicyInput(input);
      tx.recordCfcDereferenceTrace(trace);

      const result = await tx.commit().settled;

      expect(result.error?.name).toBe("CfcCommitRefusalError");
      const state = tx.getCfcState();
      expect(state.prepare.status).toBe("invalidated");
      expect(state.writePolicyInputs).toEqual([]);
      expect(state.writePolicyInputIdentities.size).toBe(0);
      expect(state.dereferenceTraces).toEqual([]);
    });

    it("releases them when the commit promise rejects", async () => {
      const tx = staged(runtime);
      tx.tx.commit = () =>
        createTransactionCommitReceipt(
          Promise.reject(new Error("forced commit promise rejection")),
        );

      await expect(tx.commit().settled).rejects.toThrow(
        "forced commit promise rejection",
      );
      await tx.postCommitEffectsSettled();

      const state = tx.getCfcState();
      expect(state.prepare.status).toBe("unprepared");
      expect(state.writePolicyInputs).toEqual([]);
      expect(state.writePolicyInputIdentities.size).toBe(0);
      expect(state.dereferenceTraces).toEqual([]);
    });

    it("hands a post-commit effect the recorded inputs before releasing them", async () => {
      let seen: number | undefined;
      const tx = staged(runtime, (committed) => {
        seen = committed.getCfcState().writePolicyInputs.length;
      });

      expect((await tx.commit().settled).error).toBeUndefined();
      await tx.postCommitEffectsSettled();

      expect(seen).toBe(1);
      expect(tx.getCfcState().writePolicyInputs).toEqual([]);
    });

    describe("with a seal destination that owns the effects", () => {
      // The destination flushes the effects after the wave that carries the
      // contribution lands, which is after the transaction settles here. A
      // transaction keeps its prepared inputs for an effect whose release
      // check may read them then, and releases them as it settles when none
      // of the effects it handed over reads them.

      let sealing: ReturnType<typeof StorageManager.emulate>;
      let serving: Runtime;
      let handedOver: {
        tx: IExtendedStorageTransaction;
        effects: readonly PostCommitSideEffect[];
      }[];

      beforeEach(() => {
        handedOver = [];
        sealing = StorageManager.emulate({ as: signer });
        serving = new Runtime({
          apiUrl: new URL(import.meta.url),
          storageManager: sealing,
          experimental: { serverExecution: true },
        });
        serving.installSealDestination({
          seal: (tx) => tx.tx.commit(),
          deferSealedEffects: (tx, effects) => {
            handedOver.push({ tx, effects });
            return true;
          },
        });
      });
      afterEach(async () => {
        await serving?.dispose();
        await sealing?.close();
      });

      /** An effect that declares it reads no preparation records. */
      const recordBlind = (): PostCommitSideEffect => ({
        id: "record-blind-effect",
        kind: "test",
        readsPreparationRecords: false,
        flush: () => {},
      });

      it("keeps them after the commit settles", async () => {
        const tx = staged(serving, () => {});

        expect((await tx.commit().settled).error).toBeUndefined();
        await tx.postCommitEffectsSettled();

        const state = tx.getCfcState();
        expect(state.prepare.status).toBe("prepared");
        expect(state.writePolicyInputs).toHaveLength(1);
        expect(state.dereferenceTraces).toHaveLength(1);
      });

      it("releases them after the commit settles when no effect it handed over reads them", async () => {
        const tx = staged(serving);
        tx.enqueuePostCommitEffect(recordBlind());

        expect((await tx.commit().settled).error).toBeUndefined();
        await tx.postCommitEffectsSettled();

        expect(handedOver).toHaveLength(1);
        const state = tx.getCfcState();
        expect(state.prepare.status).toBe("unprepared");
        expect(state.writePolicyInputs).toEqual([]);
        expect(state.writePolicyInputIdentities.size).toBe(0);
        expect(state.dereferenceTraces).toEqual([]);
      });

      it("keeps them when any effect it handed over may read them", async () => {
        const tx = staged(serving, () => {});
        tx.enqueuePostCommitEffect(recordBlind());

        expect((await tx.commit().settled).error).toBeUndefined();
        await tx.postCommitEffectsSettled();

        expect(handedOver[0]?.effects).toHaveLength(2);
        const state = tx.getCfcState();
        expect(state.prepare.status).toBe("prepared");
        expect(state.writePolicyInputs).toHaveLength(1);
        expect(state.dereferenceTraces).toHaveLength(1);
      });

      it("hands a destination that flushes later the recorded inputs of an effect that reads them", async () => {
        let seen: number | undefined;
        const tx = staged(serving, (committed) => {
          seen = committed.getCfcState().writePolicyInputs.length;
        });

        expect((await tx.commit().settled).error).toBeUndefined();
        await tx.postCommitEffectsSettled();
        expect(seen).toBeUndefined();
        for (const batch of handedOver) {
          for (const effect of batch.effects) await effect.flush(batch.tx);
        }

        expect(seen).toBe(1);
      });
    });
  });

  describe("a recorded dereference trace", () => {
    const address = (id: string, path: string[]) => ({
      space,
      id,
      scope: "space" as const,
      path,
    });

    it("is kept frozen where it stands, with its addresses and their paths", () => {
      const tx = runtime.edit();
      const trace = {
        source: address("of:holder", ["value", "link"]),
        target: address("of:held", []),
        kind: "value" as const,
      };

      tx.recordCfcDereferenceTrace(trace);

      expect(tx.getCfcState().dereferenceTraces[0]).toBe(trace);
      for (
        const object of [
          trace,
          trace.source,
          trace.source.path,
          trace.target,
          trace.target.path,
        ]
      ) {
        expect(Object.isFrozen(object)).toBe(true);
      }
      tx.abort("recorded");
    });

    it("freezes a member that is not a primitive, on the trace or an address", () => {
      const tx = runtime.edit();
      const onAddress = { type: "string" };
      const onTrace = { note: "beside the trace" };

      const withAddressMember = {
        source: { ...address("of:holder", ["value"]), schema: onAddress },
        target: address("of:held", []),
        kind: "value" as const,
      };
      const withTraceMember = {
        source: address("of:holder", ["value"]),
        target: address("of:held", []),
        kind: "value" as const,
        detail: onTrace,
      };

      tx.recordCfcDereferenceTrace(withAddressMember);
      tx.recordCfcDereferenceTrace(withTraceMember);

      expect(Object.isFrozen(onAddress)).toBe(true);
      expect(Object.isFrozen(onTrace)).toBe(true);
      tx.abort("recorded");
    });
  });

  describe("a wrapped transaction", () => {
    it("preserves document-narrowed write lookup and its compatibility fallback", () => {
      const target = {
        space,
        id: "of:fid1:wrapped-write-target" as URI,
        path: [] as const,
      };
      const details = [{
        address: { ...target, path: ["value"] },
        value: { title: "bounded" },
      }] as unknown as TransactionWriteDetail[];

      const narrowed = new TransactionWrapper({
        getWriteDetailsForTarget: (requested: typeof target) => {
          expect(requested).toEqual(target);
          return details;
        },
        getWriteDetails: () => {
          throw new Error("must preserve the narrowed lookup");
        },
      } as unknown as IExtendedStorageTransaction);
      expect([...narrowed.getWriteDetailsForTarget(target)]).toEqual(details);

      const compatible = new TransactionWrapper({
        getWriteDetails: (requestedSpace: MemorySpace) => {
          expect(requestedSpace).toBe(space);
          return details;
        },
      } as unknown as IExtendedStorageTransaction);
      expect([...compatible.getWriteDetailsForTarget(target)]).toEqual(details);
    });

    it("answers for the instant as the transaction it wraps does", async () => {
      const { tx, cell } = await seeded("wrapped-instant");
      const wrapper = createNonReactiveTransaction(tx);
      try {
        expect(wrapper.hasWrites()).toBe(false);

        const view = cell.withTx(wrapper).get() as { title: string };
        cell.withTx(tx).key("title").set("after");

        expect(wrapper.hasWrites()).toBe(true);
        // The wrapper carried the epoch down, so the view it handed back keeps
        // describing the moment it was taken.
        expect(view.title).toBe("before");
        expect((cell.withTx(wrapper).get() as { title: string }).title).toBe(
          "after",
        );
      } finally {
        await tx.commit().settled;
      }
    });

    it("records a refusal detail on the transaction it wraps", async () => {
      const { tx } = await seeded("wrapped-refusal-detail");
      const wrapper = createNonReactiveTransaction(tx);
      try {
        wrapper.recordCfcRefusalDetail({
          gate: "sink-ceiling",
          sink: "fetchText",
          offendingAtoms: ['"medical"'],
          inputs: [],
          attribution: "none",
          reason: "sink-request confidentiality exceeds ceiling for " +
            'fetchText: "medical"',
        });

        // The wrapper shares the inner transaction's CFC state, so a gate
        // that refuses while running under a wrapper describes itself to the
        // transaction that will be asked for the refusal.
        expect(tx.getCfcState().refusalDetails).toEqual([{
          gate: "sink-ceiling",
          sink: "fetchText",
          offendingAtoms: ['"medical"'],
          inputs: [],
          attribution: "none",
          reason: "sink-request confidentiality exceeds ceiling for " +
            'fetchText: "medical"',
        }]);
      } finally {
        await tx.commit().settled;
      }
    });
  });

  describe("document schema-policy inputs", () => {
    it("includes later inputs across scopes while excluding other documents", async () => {
      const otherSpace = (await Identity.fromPassphrase("policy-input-other"))
        .did();
      const tx = runtime.edit();
      const wrapped = createNonReactiveTransaction(tx);
      const target = {
        space,
        id: "of:policy",
        scope: "space",
        path: [],
      } as const;
      expect(wrapped.getCfcSchemaPolicyInputs(space, target.id)).toEqual([]);
      const first = { kind: "schema", target, schema: SCHEMA } as const;
      tx.recordCfcWritePolicyInput(first);
      tx.recordCfcWritePolicyInput({
        kind: "schema",
        target: { ...target, id: "of:other" },
        schema: SCHEMA,
      });
      tx.recordCfcWritePolicyInput({
        kind: "schema",
        target: { ...target, space: otherSpace },
        schema: SCHEMA,
      });
      tx.recordCfcWritePolicyInput({
        kind: "custom",
        target,
        name: "other-kind",
        value: null,
      });
      const second = {
        kind: "schema",
        target: { ...target, scope: "user", path: ["title"] },
        schema: { type: "string" },
      } as const;
      wrapped.recordCfcWritePolicyInput(second);
      expect(tx.getCfcSchemaPolicyInputs(space, target.id)).toEqual([
        first,
        second,
      ]);
      expect(wrapped.getCfcSchemaPolicyInputs(space, target.id)).toEqual([
        first,
        second,
      ]);
      expect(tx.getCfcState().writePolicyInputs).toHaveLength(5);
      tx.abort();
      const fresh = runtime.edit();
      expect(fresh.getCfcSchemaPolicyInputs(space, target.id)).toEqual([]);
      fresh.abort();
    });

    it("protects the indexed inputs and their nested schema from mutation", () => {
      const tx = runtime.edit();
      const target = {
        space,
        id: "of:immutable-policy",
        scope: "space",
        path: [],
      } as const;
      tx.recordCfcWritePolicyInput({ kind: "schema", target, schema: SCHEMA });
      const inputs = tx.getCfcSchemaPolicyInputs(space, target.id);
      expect(() => Reflect.set(inputs, "length", 0)).toThrow("read-only");
      expect(Reflect.set(inputs[0].target, "id", "of:corrupted")).toBe(false);
      expect(Reflect.set(SCHEMA.properties.title, "type", "number")).toBe(
        false,
      );
      expect(tx.getCfcSchemaPolicyInputs(space, target.id)).toHaveLength(1);
      expect(tx.getCfcState().writePolicyInputs).toHaveLength(1);
      tx.abort();
    });
  });

  describe("a write-policy input's recorder", () => {
    // A gate that ACTS on a write-policy input asks who recorded it, because
    // this method is on the public interface and pattern-authored code
    // reaches the transaction its cells are bound to. The authorization
    // travels as an argument of the one call that carries it, so the answer
    // has to be per input rather than per transaction.

    const input = (id: string) =>
      ({
        kind: "structural-provenance",
        target: { space, id, scope: "space", path: [] },
        claim: CFC_STRUCTURAL_PROVENANCE_RUNTIME_OWNED_STORE,
        sources: [],
      }) as const;

    it("returns `true` for an input recorded with the authorization", async () => {
      const tx = runtime.edit();
      try {
        tx.recordCfcWritePolicyInput(
          {
            ...input("of:authorized"),
            sources: [{ space, id: "of:owner", scope: "space", path: [] }],
          },
          runtimeWritePolicyAuthorization,
        );
        const [recorded] = tx.getCfcState().writePolicyInputs;
        expect(tx.isRuntimeWritePolicyInput(recorded)).toBe(true);
        expect(tx.isRuntimeOwnedStore(
          space,
          "of:authorized",
          runtimeWritePolicyAuthorization,
        )).toBe(true);
        expect(tx.isEnrolledRuntimeOwnedStore(
          space,
          "of:authorized",
          runtimeWritePolicyAuthorization,
        )).toBe(false);
        expect(tx.usesDerivedRuntimeOwnedStoreLabels(
          space,
          "of:authorized",
          runtimeWritePolicyAuthorization,
        )).toBe(false);
      } finally {
        await tx.commit().settled;
      }
    });

    it("returns `false` for an input recorded without it", async () => {
      const tx = runtime.edit();
      try {
        tx.recordCfcWritePolicyInput(input("of:unauthorized"));
        const [recorded] = tx.getCfcState().writePolicyInputs;
        expect(tx.isRuntimeWritePolicyInput(recorded)).toBe(false);
      } finally {
        await tx.commit().settled;
      }
    });

    it("answers per input rather than per transaction", async () => {
      // The mark reaches the one input its call carried, so recording an
      // authorized input does not lend the mark to an unauthorized one
      // beside it — in either order.
      const tx = runtime.edit();
      try {
        tx.recordCfcWritePolicyInput(
          input("of:first-authorized"),
          runtimeWritePolicyAuthorization,
        );
        tx.recordCfcWritePolicyInput(input("of:then-plain"));
        tx.recordCfcWritePolicyInput(
          input("of:then-authorized"),
          runtimeWritePolicyAuthorization,
        );
        expect(
          tx.getCfcState().writePolicyInputs.map((recorded) =>
            tx.isRuntimeWritePolicyInput(recorded)
          ),
        ).toEqual([true, false, true]);
      } finally {
        await tx.commit().settled;
      }
    });

    it("returns `false` for an input this transaction never recorded", async () => {
      // The mark is held by reference to the frozen record the transaction
      // owns, so a look-alike built outside it answers `false` however
      // exactly its fields match.
      const tx = runtime.edit();
      try {
        tx.recordCfcWritePolicyInput(
          input("of:owned"),
          runtimeWritePolicyAuthorization,
        );
        expect(tx.isRuntimeWritePolicyInput(input("of:owned"))).toBe(false);
      } finally {
        await tx.commit().settled;
      }
    });
  });

  describe("a piece-setup store's derived labels", () => {
    const input = (id: string) => ({
      kind: "structural-provenance",
      target: { space, id, scope: "space", path: [] },
      claim: CFC_STRUCTURAL_PROVENANCE_PIECE_SETUP_STORE,
      sources: [{ space, id: "of:owner", scope: "space", path: [] }],
    } as const);

    it("marks through a wrapper without enrolling the store", async () => {
      const tx = runtime.edit();
      const wrapper = createNonReactiveTransaction(tx);
      try {
        wrapper.recordCfcWritePolicyInput(
          input("of:setup"),
          runtimeWritePolicyAuthorization,
        );
        for (const reader of [tx, wrapper]) {
          expect(reader.isRuntimeOwnedStore(
            space,
            "of:setup",
            runtimeWritePolicyAuthorization,
          )).toBe(true);
          expect(reader.usesDerivedRuntimeOwnedStoreLabels(
            space,
            "of:setup",
            runtimeWritePolicyAuthorization,
          )).toBe(true);
          expect(reader.isEnrolledRuntimeOwnedStore(
            space,
            "of:setup",
            runtimeWritePolicyAuthorization,
          )).toBe(false);
          expect(reader.usesDerivedRuntimeOwnedStoreLabels(space, "of:setup"))
            .toBe(false);
          expect(reader.usesDerivedRuntimeOwnedStoreLabels(
            space,
            "of:another-store",
            runtimeWritePolicyAuthorization,
          )).toBe(false);
        }
      } finally {
        await tx.commit().settled;
      }
    });

    it("does not grant ownership to an unauthorized setup claim", async () => {
      const tx = runtime.edit();
      try {
        tx.recordCfcWritePolicyInput(input("of:unauthorized-setup"));
        expect(tx.isRuntimeOwnedStore(
          space,
          "of:unauthorized-setup",
          runtimeWritePolicyAuthorization,
        )).toBe(false);
        expect(tx.usesDerivedRuntimeOwnedStoreLabels(
          space,
          "of:unauthorized-setup",
          runtimeWritePolicyAuthorization,
        )).toBe(false);
      } finally {
        await tx.commit().settled;
      }
    });

    it("does not grant ownership from an owner in another space", async () => {
      const otherSpace = (await Identity.fromPassphrase("setup-other-space"))
        .did();
      const tx = runtime.edit();
      try {
        tx.recordCfcWritePolicyInput({
          ...input("of:foreign-owner"),
          sources: [{
            space: otherSpace,
            id: "of:owner",
            scope: "space",
            path: [],
          }],
        }, runtimeWritePolicyAuthorization);
        expect(tx.isRuntimeOwnedStore(
          space,
          "of:foreign-owner",
          runtimeWritePolicyAuthorization,
        )).toBe(false);
        expect(tx.usesDerivedRuntimeOwnedStoreLabels(
          space,
          "of:foreign-owner",
          runtimeWritePolicyAuthorization,
        )).toBe(false);
      } finally {
        await tx.commit().settled;
      }
    });

    it("does not grant ownership to a claim for part of a document", async () => {
      const tx = runtime.edit();
      try {
        tx.recordCfcWritePolicyInput({
          ...input("of:partly-setup"),
          target: {
            space,
            id: "of:partly-setup",
            scope: "space",
            path: ["value"],
          },
        }, runtimeWritePolicyAuthorization);
        expect(tx.isRuntimeOwnedStore(
          space,
          "of:partly-setup",
          runtimeWritePolicyAuthorization,
        )).toBe(false);
        expect(tx.usesDerivedRuntimeOwnedStoreLabels(
          space,
          "of:partly-setup",
          runtimeWritePolicyAuthorization,
        )).toBe(false);
      } finally {
        await tx.commit().settled;
      }
    });

    it("does not grant ownership to a claim without an owner", async () => {
      const tx = runtime.edit();
      try {
        tx.recordCfcWritePolicyInput({
          ...input("of:ownerless-setup"),
          sources: [],
        }, runtimeWritePolicyAuthorization);
        expect(tx.isRuntimeOwnedStore(
          space,
          "of:ownerless-setup",
          runtimeWritePolicyAuthorization,
        )).toBe(false);
        expect(tx.usesDerivedRuntimeOwnedStoreLabels(
          space,
          "of:ownerless-setup",
          runtimeWritePolicyAuthorization,
        )).toBe(false);
      } finally {
        await tx.commit().settled;
      }
    });

    for (const outcome of ["commit", "abort"] as const) {
      it(`does not carry setup ownership beyond ${outcome}`, async () => {
        // Setup grants last for their transaction; subsequent writes need a
        // live piece's enrollment rather than a remembered setup claim.
        const first = runtime.edit();
        first.recordCfcWritePolicyInput(
          input("of:setup-earlier"),
          runtimeWritePolicyAuthorization,
        );
        expect(first.usesDerivedRuntimeOwnedStoreLabels(
          space,
          "of:setup-earlier",
          runtimeWritePolicyAuthorization,
        )).toBe(true);
        expect(first.isEnrolledRuntimeOwnedStore(
          space,
          "of:setup-earlier",
          runtimeWritePolicyAuthorization,
        )).toBe(false);
        if (outcome === "commit") {
          await first.commit().settled;
        } else {
          first.abort();
        }

        const later = runtime.edit();
        try {
          expect(later.isRuntimeOwnedStore(
            space,
            "of:setup-earlier",
            runtimeWritePolicyAuthorization,
          )).toBe(false);
          expect(later.usesDerivedRuntimeOwnedStoreLabels(
            space,
            "of:setup-earlier",
            runtimeWritePolicyAuthorization,
          )).toBe(false);
          expect(later.isEnrolledRuntimeOwnedStore(
            space,
            "of:setup-earlier",
            runtimeWritePolicyAuthorization,
          )).toBe(false);
        } finally {
          await later.commit().settled;
        }
      });
    }
  });

  describe("the enrollment of a store the runtime owns", () => {
    // The enrollment answers for the whole runtime rather than for one
    // transaction, which is what carries it to the reactive updates and
    // settled requests that fill such a store. Every id in it is derivable
    // from a piece's cause, so the answer takes the runtime's mark: without
    // it, pattern-authored code reaching `cell.tx` could ask whether a given
    // piece is running here.

    const address = (id: string) =>
      ({ space, id, scope: "space", path: [] }) as const;

    it("answers for a store a previous transaction enrolled", async () => {
      const first = runtime.edit();
      first.enrollRuntimeOwnedStore(
        address("of:enrolled"),
        "owner-key",
        runtimeWritePolicyAuthorization,
      );
      await first.commit().settled;

      const later = runtime.edit();
      try {
        expect(
          later.isRuntimeOwnedStore(
            space,
            "of:enrolled",
            runtimeWritePolicyAuthorization,
          ),
        ).toBe(true);
        expect(
          later.isEnrolledRuntimeOwnedStore(
            space,
            "of:enrolled",
            runtimeWritePolicyAuthorization,
          ),
        ).toBe(true);
        expect(later.usesDerivedRuntimeOwnedStoreLabels(
          space,
          "of:enrolled",
          runtimeWritePolicyAuthorization,
        )).toBe(true);
      } finally {
        await later.commit().settled;
      }
    });

    it("answers `false` to a caller without the runtime's mark", async () => {
      const tx = runtime.edit();
      try {
        tx.enrollRuntimeOwnedStore(
          address("of:unmarked-reader"),
          "owner-key",
          runtimeWritePolicyAuthorization,
        );
        expect(tx.isRuntimeOwnedStore(space, "of:unmarked-reader"))
          .toBe(false);
        expect(
          tx.isRuntimeOwnedStore(
            space,
            "of:unmarked-reader",
            runtimeWritePolicyAuthorization,
          ),
        ).toBe(true);
        expect(tx.isEnrolledRuntimeOwnedStore(space, "of:unmarked-reader"))
          .toBe(false);
        expect(
          tx.isEnrolledRuntimeOwnedStore(
            space,
            "of:unmarked-reader",
            runtimeWritePolicyAuthorization,
          ),
        ).toBe(true);
      } finally {
        await tx.commit().settled;
      }
    });

    it("is answered through a wrapper as through what it wraps", async () => {
      const tx = runtime.edit();
      const wrapper = createNonReactiveTransaction(tx);
      try {
        tx.enrollRuntimeOwnedStore(
          address("of:through-a-wrapper"),
          "owner-key",
          runtimeWritePolicyAuthorization,
        );
        expect(
          wrapper.isRuntimeOwnedStore(
            space,
            "of:through-a-wrapper",
            runtimeWritePolicyAuthorization,
          ),
        ).toBe(true);
        expect(
          wrapper.isEnrolledRuntimeOwnedStore(
            space,
            "of:through-a-wrapper",
            runtimeWritePolicyAuthorization,
          ),
        ).toBe(true);
        expect(
          wrapper.isRuntimeOwnedStore(space, "of:through-a-wrapper"),
        ).toBe(false);
        expect(
          wrapper.isEnrolledRuntimeOwnedStore(space, "of:through-a-wrapper"),
        ).toBe(false);
        expect(wrapper.usesDerivedRuntimeOwnedStoreLabels(
          space,
          "of:through-a-wrapper",
          runtimeWritePolicyAuthorization,
        )).toBe(true);
        expect(wrapper.usesDerivedRuntimeOwnedStoreLabels(
          space,
          "of:through-a-wrapper",
        )).toBe(false);
      } finally {
        await tx.commit().settled;
      }
    });

    it("enrolls through a wrapper into what it wraps", async () => {
      const tx = runtime.edit();
      const wrapper = createNonReactiveTransaction(tx);
      try {
        wrapper.enrollRuntimeOwnedStore(
          address("of:enrolled-through-a-wrapper"),
          "owner-key",
          runtimeWritePolicyAuthorization,
        );
        expect(
          tx.isRuntimeOwnedStore(
            space,
            "of:enrolled-through-a-wrapper",
            runtimeWritePolicyAuthorization,
          ),
        ).toBe(true);
        expect(
          tx.isEnrolledRuntimeOwnedStore(
            space,
            "of:enrolled-through-a-wrapper",
            runtimeWritePolicyAuthorization,
          ),
        ).toBe(true);
      } finally {
        await tx.commit().settled;
      }
    });

    it("answers for a store enrolled at a different scope instance", async () => {
      // The store key omits scope deliberately: the scope instances of one
      // causal cell are instances of the same store, materialized for the
      // same piece, so an enrollment made while the store was addressed at
      // one scope has to answer the write that arrives at another. Keying on
      // scope would enroll whichever instance the runtime minted first and
      // refuse the rest.
      const tx = runtime.edit();
      try {
        tx.enrollRuntimeOwnedStore(
          { space, id: "of:scoped-instance", scope: "session", path: [] },
          "owner-key",
          runtimeWritePolicyAuthorization,
        );
        expect(
          tx.isRuntimeOwnedStore(
            space,
            "of:scoped-instance",
            runtimeWritePolicyAuthorization,
          ),
        ).toBe(true);
        expect(
          tx.isEnrolledRuntimeOwnedStore(
            space,
            "of:scoped-instance",
            runtimeWritePolicyAuthorization,
          ),
        ).toBe(true);
      } finally {
        await tx.commit().settled;
      }
    });

    it("takes one handover of the runtime's set, not two", async () => {
      // `Runtime.edit` hands its set to every transaction it makes, so a
      // second handover would swap the set a transaction already answers
      // from.
      const tx = runtime.edit() as ExtendedStorageTransaction;
      try {
        expect(() => tx.configureRuntimeOwnedStores(new RuntimeOwnedStores()))
          .toThrow("already configured");
      } finally {
        await tx.commit().settled;
      }
    });
  });

  describe("the marking of a store no schema declares a policy on", () => {
    // The §8.12.4 writer-fit measurement quantifies over the paths a schema
    // could have declared a policy at. Two id classes it reads off the id;
    // this is the answer for a document whose id says nothing, which the
    // runtime names as it writes it. The marker lasts for the transaction
    // that recorded it, with no enrollment beside it, because the
    // measurement only ever runs over documents that transaction wrote.

    const mark = (
      tx: ReturnType<Runtime["edit"]>,
      id: string,
      { authorized = true, path = [] as readonly string[] } = {},
    ) =>
      tx.recordCfcWritePolicyInput({
        kind: "structural-provenance",
        target: { space, id, scope: "space", path: [...path] },
        claim: CFC_STRUCTURAL_PROVENANCE_UNDECLARABLE_STORE,
        sources: [],
      }, authorized ? runtimeWritePolicyAuthorization : undefined);

    it("answers for a document this transaction marked", async () => {
      const tx = runtime.edit();
      try {
        expect(
          tx.isUndeclarablePolicyStore(
            space,
            "of:marked",
            runtimeWritePolicyAuthorization,
          ),
        ).toBe(false);
        mark(tx, "of:marked");
        expect(
          tx.isUndeclarablePolicyStore(
            space,
            "of:marked",
            runtimeWritePolicyAuthorization,
          ),
        ).toBe(true);
        // The marker names a document, not the transaction.
        expect(
          tx.isUndeclarablePolicyStore(
            space,
            "of:not-marked",
            runtimeWritePolicyAuthorization,
          ),
        ).toBe(false);
      } finally {
        await tx.commit().settled;
      }
    });

    it("answers `false` to a caller without the runtime's mark", async () => {
      const tx = runtime.edit();
      try {
        mark(tx, "of:unmarked-reader");
        expect(tx.isUndeclarablePolicyStore(space, "of:unmarked-reader"))
          .toBe(false);
        expect(
          tx.isUndeclarablePolicyStore(
            space,
            "of:unmarked-reader",
            runtimeWritePolicyAuthorization,
          ),
        ).toBe(true);
      } finally {
        await tx.commit().settled;
      }
    });

    it("counts a marker recorded without the runtime's mark for nothing", async () => {
      // The gate ACTS on this claim, and the recording method is public, so
      // an input's own fields say only what its recorder wrote.
      const tx = runtime.edit();
      try {
        mark(tx, "of:forged", { authorized: false });
        expect(
          tx.isUndeclarablePolicyStore(
            space,
            "of:forged",
            runtimeWritePolicyAuthorization,
          ),
        ).toBe(false);
      } finally {
        await tx.commit().settled;
      }
    });

    it("counts a marker naming a path inside the document for nothing", async () => {
      // Whether a schema could have declared a policy is a question about the
      // document, so the marker answers for the whole of one.
      const tx = runtime.edit();
      try {
        mark(tx, "of:partly-marked", { path: ["delegatedModuleIdentities"] });
        expect(
          tx.isUndeclarablePolicyStore(
            space,
            "of:partly-marked",
            runtimeWritePolicyAuthorization,
          ),
        ).toBe(false);
      } finally {
        await tx.commit().settled;
      }
    });

    it("is answered through a wrapper as through what it wraps", async () => {
      const tx = runtime.edit();
      const wrapper = createNonReactiveTransaction(tx);
      try {
        mark(tx, "of:marked-through-a-wrapper");
        expect(
          wrapper.isUndeclarablePolicyStore(
            space,
            "of:marked-through-a-wrapper",
            runtimeWritePolicyAuthorization,
          ),
        ).toBe(true);
        expect(
          wrapper.isUndeclarablePolicyStore(
            space,
            "of:marked-through-a-wrapper",
          ),
        ).toBe(false);
      } finally {
        await tx.commit().settled;
      }
    });

    it("does not answer for a store a previous transaction marked", async () => {
      // The other half of "no enrollment beside it": a marker dies with its
      // transaction, and nothing carries it forward.
      const first = runtime.edit();
      mark(first, "of:marked-earlier");
      await first.commit().settled;

      const later = runtime.edit();
      try {
        expect(
          later.isUndeclarablePolicyStore(
            space,
            "of:marked-earlier",
            runtimeWritePolicyAuthorization,
          ),
        ).toBe(false);
      } finally {
        await later.commit().settled;
      }
    });
  });

  it("reports a committed seq through the sample wrapper", async () => {
    // `Cell.sample()` and `Cell.sink()` hand out this wrapper, and the
    // accessor is optional on the interface, so a wrapper that dropped it
    // would compile and answer undefined for a commit the wrapped
    // transaction knows the seq of.

    const tx = runtime.edit();
    runtime.getCell(space, "wrapped committed seq", undefined, tx).set({
      title: "after",
    });
    const wrapper = createNonReactiveTransaction(tx);
    expect(wrapper.committedSeq?.(space)).toBeUndefined();

    await tx.commit().settled;

    const seq = tx.committedSeq?.(space);
    expect(seq).toBeGreaterThan(0);
    expect(wrapper.committedSeq?.(space)).toBe(seq);
  });

  describe("a seal destination that discards the transaction", () => {
    // The commit writes a reserved CFC grant document outside `writeCfcGrant`,
    // which the CFC boundary pass refuses as an unprivileged write to policy
    // state. A destination that drops the writes instead of sealing them
    // leaves the pass nothing to guard, so the commit seals without running
    // it.

    /** How many commits the CFC write gate has refused in this process. */
    const policyRefusals = (): number => {
      const cfc = getLoggerCountsBreakdown().cfc;
      return typeof cfc === "object" ? cfc["write-policy-gate"]?.total ?? 0 : 0;
    };

    let discarding: ReturnType<typeof StorageManager.emulate>;
    let serving: Runtime;
    let discards: boolean;
    let sealed: number;

    beforeEach(() => {
      discarding = StorageManager.emulate({ as: signer });
      serving = new Runtime({
        apiUrl: new URL(import.meta.url),
        storageManager: discarding,
        experimental: { serverExecution: true },
        cfcEnforcementMode: "enforce-explicit",
        cfcFlowLabels: "off",
        cfcWriteFloor: "off",
        cfcTriggerReadGating: false,
        cfcDecomposedEnvelopes: false,
        cfcPolicyEvaluation: "off",
        cfcLabelMetadataProtection: "off",
        cfcDeclaredMonotonicity: "off",
      });
      discards = false;
      sealed = 0;
      serving.installSealDestination({
        discards: () => discards,
        seal: (tx) => {
          sealed++;
          return discards ? Promise.resolve({ ok: {} }) : tx.tx.commit();
        },
      });
    });
    afterEach(async () => {
      await serving?.dispose();
      await discarding?.close();
    });

    /**
     * Commits the write the boundary pass refuses, prepared first as the
     * scheduler prepares a handler's transaction, and returns the result with
     * the write-policy refusals the runtime reported meanwhile. `between` runs
     * after the preparation and before the commit, where the destination's
     * answer can change.
     */
    const commitRefusedWrite = async (between: () => void = () => {}) => {
      const refusedBefore = policyRefusals();
      const tx = serving.edit();
      tx.setCfcEnforcementMode("enforce-explicit");
      tx.writeOrThrow({
        space,
        id: `${CFC_GRANT_ID_PREFIX}discarded-probe` as URI,
        type: "application/json",
        path: ["value"],
      }, { forged: true });
      serving.prepareTxForCommit(tx);
      between();
      const result = await tx.commit().settled;
      return { result, refused: policyRefusals() - refusedBefore };
    };

    it("refuses the write when the destination seals it", async () => {
      const { result, refused } = await commitRefusedWrite();

      expect(result.error?.name).toBe("CfcCommitRefusalError");
      expect(result.error?.message).toContain(
        "unprivileged write to protected runtime surface",
      );
      expect(refused).toBeGreaterThan(0);
      expect(sealed).toBe(0);
    });

    it("hands the write to the destination, reporting no refusal, when the destination discards it", async () => {
      discards = true;

      const { result, refused } = await commitRefusedWrite();

      expect(result.error).toBeUndefined();
      expect(refused).toBe(0);
      expect(sealed).toBe(1);
    });

    it("refuses the write at commit when the destination discarded it at preparation but seals it now", async () => {
      // The overlay prunes its memory of terminal intents, so a run it would
      // have dropped at preparation can be one it seals at commit. The commit
      // asks again, and runs the pass the preparation skipped.
      discards = true;

      const { result, refused } = await commitRefusedWrite(() => {
        discards = false;
      });

      expect(result.error?.name).toBe("CfcCommitRefusalError");
      expect(result.error?.message).toContain(
        "unprivileged write to protected runtime surface",
      );
      expect(refused).toBeGreaterThan(0);
      expect(sealed).toBe(0);
    });

    it("hands the destination a write the pass refused at preparation, when the destination discards it at commit", async () => {
      // The pass ran at preparation and reported its refusal. The commit does
      // not fail on that verdict: the destination drops the writes, so the
      // refused write reaches no store and no reader.
      const { result, refused } = await commitRefusedWrite(() => {
        discards = true;
      });

      expect(result.error).toBeUndefined();
      expect(refused).toBeGreaterThan(0);
      expect(sealed).toBe(1);
    });
  });
});
