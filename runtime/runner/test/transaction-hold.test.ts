import { expect } from "@std/expect";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { Identity } from "@commonfabric/identity";
import type { ScopeKeyIdentity } from "@commonfabric/memory/v2";
import { StorageManager } from "@commonfabric/runner/storage/cache.deno";
import { makeFrame } from "../src/builder/pattern.ts";
import type { Frame } from "../src/builder/types.ts";
import { stampWaveRunContext } from "../src/executor/wave.ts";
import { Runtime } from "../src/runtime.ts";
import { stampSpeculationRunContext } from "../src/speculation/overlay-destination.ts";
import type { IExtendedStorageTransaction } from "../src/storage/interface.ts";
import {
  holdTransaction,
  releaseFrameTransactionOnCommit,
  retainTransaction,
  transactionOf,
} from "../src/transaction-hold.ts";

const signer = await Identity.fromPassphrase("transaction hold");
const space = signer.did();

describe("transaction-hold", () => {
  let runtime: Runtime;
  let storageManager: ReturnType<typeof StorageManager.emulate>;

  beforeEach(() => {
    storageManager = StorageManager.emulate({ as: signer });
    runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager,
    });
  });

  afterEach(async () => {
    await runtime.dispose();
    await storageManager.close();
  });

  /** Returns an open transaction that has written to one cell. */
  const writing = (cause: string) => {
    const tx = runtime.edit();
    runtime.getCell<number>(space, cause, undefined, tx).set(1);
    return tx;
  };

  /** Commits `tx`, and throws if the commit failed. */
  const commit = async (tx: IExtendedStorageTransaction) => {
    const { error } = await tx.commit().settled;
    if (error) throw new Error(`The commit failed: ${error.message}`);
  };

  /** Aborts `tx` and waits for its commit to settle as failed. */
  const fail = async (tx: IExtendedStorageTransaction) => {
    tx.abort("the test aborts it");
    await tx.commit().settled;
  };

  /** Returns a frame carrying `tx`, built without `makeFrame()`. */
  const frameWith = (tx: IExtendedStorageTransaction): Frame => ({
    reactives: new Set(),
    generatedIdCounter: 0,
    runtime,
    tx,
    space,
  });

  describe("holdTransaction()", () => {
    it("returns one hold for each transaction", () => {
      const tx = writing("one hold");

      expect(holdTransaction(tx)).toBe(holdTransaction(tx));
      expect(holdTransaction(runtime.edit())).not.toBe(holdTransaction(tx));
    });

    it("returns a hold whose transaction is there until it commits, and gone after", async () => {
      const tx = writing("until commit");
      const hold = holdTransaction(tx)!;
      expect(hold.tx).toBe(tx);
      expect(hold.released).toBe(false);

      await commit(tx);

      expect(hold.tx).toBeUndefined();
      expect(hold.released).toBe(true);
    });

    it("returns a released hold for a transaction that committed before it had one", async () => {
      const tx = runtime.edit();
      await commit(tx);

      expect(holdTransaction(tx)?.released).toBe(true);
    });

    it("returns a hold that keeps the scope identity of its transaction", async () => {
      const identity = { principal: signer.did() } as ScopeKeyIdentity;
      const tx = runtime.edit();
      tx.tx.scopeKeyIdentity = identity;
      const hold = holdTransaction(tx)!;
      runtime.getCell<number>(space, "identity", undefined, tx).set(1);

      await commit(tx);

      expect(hold.scopeKeyIdentity).toEqual(identity);
    });

    it("returns a hold that keeps the speculation stamp of its transaction's run", async () => {
      const tx = writing("speculation");
      stampSpeculationRunContext(tx, {
        actionId: "action",
        kind: "event-handler",
        eventId: "event",
      });
      const hold = holdTransaction(tx)!;

      await commit(tx);

      expect(hold.released).toBe(true);
      expect(hold.speculationRun).toEqual({
        kind: "event-handler",
        eventId: "event",
      });
    });

    it("returns a hold that keeps whether its transaction belonged to a served run", async () => {
      const served = writing("served");
      stampWaveRunContext(served, { actionId: "action", kind: "derivation" });
      const servedHold = holdTransaction(served)!;
      const unserved = writing("unserved");
      const unservedHold = holdTransaction(unserved)!;

      await commit(served);
      await commit(unserved);

      expect(servedHold.released).toBe(true);
      expect(servedHold.servedRun).toBe(true);
      expect(servedHold.speculationRun).toBeUndefined();
      expect(unservedHold.servedRun).toBe(false);
    });

    it("returns `undefined` for a read-only transaction", () => {
      expect(holdTransaction(runtime.readTx())).toBeUndefined();
    });

    it("returns `undefined` for a transaction marked for lazy materialization", () => {
      const tx = runtime.edit();
      tx.markLazyMaterialize();

      expect(holdTransaction(tx)).toBeUndefined();
    });

    it("returns a hold that keeps a transaction marked for lazy materialization after it was made", async () => {
      const tx = writing("marked later");
      const hold = holdTransaction(tx)!;
      tx.markLazyMaterialize();

      await commit(tx);

      expect(hold.tx).toBe(tx);
    });

    it("returns a hold that keeps a transaction whose commit failed", async () => {
      const tx = writing("failed");
      const hold = holdTransaction(tx)!;
      await fail(tx);

      expect(hold.tx).toBe(tx);
    });

    it("returns `undefined` for a transaction whose commit failed before it had a hold", async () => {
      const tx = runtime.edit();
      await fail(tx);

      expect(holdTransaction(tx)).toBeUndefined();
    });
  });

  describe("transactionOf()", () => {
    it("returns the held transaction until it commits, and `undefined` after", async () => {
      const tx = writing("transaction of");
      const hold = holdTransaction(tx)!;
      expect(transactionOf(hold)).toBe(tx);

      await commit(tx);

      expect(transactionOf(hold)).toBeUndefined();
    });

    it("returns a transaction given in place of a hold", () => {
      const tx = runtime.readTx();

      expect(transactionOf(tx)).toBe(tx);
      expect(transactionOf(undefined)).toBeUndefined();
    });
  });

  describe("retainTransaction()", () => {
    it("has the hold keep a transaction that commits until the returned function is called", async () => {
      const tx = writing("retained");
      const hold = holdTransaction(tx)!;
      const releaseTransaction = retainTransaction(tx);

      await commit(tx);
      expect(hold.tx).toBe(tx);

      releaseTransaction();
      expect(hold.tx).toBeUndefined();
    });

    it("has the hold keep the transaction until every caller has called its function", async () => {
      const tx = writing("retained twice");
      const hold = holdTransaction(tx)!;
      const first = retainTransaction(tx);
      const second = retainTransaction(tx);
      await commit(tx);

      first();
      first();
      expect(hold.tx).toBe(tx);

      second();
      expect(hold.tx).toBeUndefined();
    });

    it("has the hold release a transaction that commits after the returned function is called", async () => {
      const tx = writing("retained briefly");
      const hold = holdTransaction(tx)!;
      retainTransaction(tx)();

      await commit(tx);

      expect(hold.tx).toBeUndefined();
    });

    it("returns a function that does nothing for a transaction with no hold", () => {
      const tx = runtime.readTx();

      expect(() => retainTransaction(tx)()).not.toThrow();
      expect(holdTransaction(tx)).toBeUndefined();
    });
  });

  describe("releaseFrameTransactionOnCommit()", () => {
    it("has the frame release its transaction once it commits", async () => {
      const tx = writing("frame");
      const frame = frameWith(tx);
      releaseFrameTransactionOnCommit(frame);
      expect(frame.tx).toBe(tx);

      await commit(tx);

      expect(frame.tx).toBeUndefined();
      expect(frame.space).toBe(space);
    });

    it("has the frame keep a transaction whose commit failed", async () => {
      const tx = writing("frame failed");
      const frame = frameWith(tx);
      releaseFrameTransactionOnCommit(frame);
      await fail(tx);

      expect(frame.tx).toBe(tx);
    });

    it("leaves a frame that has since taken another transaction with that one", async () => {
      const tx = writing("frame moved");
      const frame = frameWith(tx);
      releaseFrameTransactionOnCommit(frame);
      const other = runtime.edit();
      frame.tx = other;

      await commit(tx);

      expect(frame.tx).toBe(other);
    });

    it("has a frame made after its transaction committed keep it", async () => {
      const tx = writing("frame late");
      await commit(tx);
      const frame = frameWith(tx);
      releaseFrameTransactionOnCommit(frame);

      expect(frame.tx).toBe(tx);
    });

    it("has the frame's `unsafe_binding` release the transaction with it", async () => {
      const tx = writing("binding");
      const frame: Frame = {
        ...frameWith(tx),
        unsafe_binding: {
          pattern: {} as never,
          materialize: () => {},
          space,
          tx,
        },
      };
      releaseFrameTransactionOnCommit(frame);

      await commit(tx);

      expect(frame.tx).toBeUndefined();
      expect(frame.unsafe_binding?.tx).toBeUndefined();
      expect(frame.unsafe_binding?.space).toBe(space);
    });

    it("is what `makeFrame()` does with a frame it builds", async () => {
      const tx = writing("made frame");
      const frame = makeFrame({ runtime, tx, space });

      await commit(tx);

      expect(frame.tx).toBeUndefined();
    });
  });
});
