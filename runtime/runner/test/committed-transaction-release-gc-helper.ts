/**
 * Helper for `committed-transaction-release.test.ts`. Runs in its own process
 * so that it can force a collection (`--v8-flags=--expose-gc`) and cross a
 * real task boundary, which a `WeakRef` needs before it can report its target
 * collected; the package's fake-clock preload would freeze that boundary.
 *
 * Each case makes something in a transaction, commits the transaction, keeps
 * what it made, and drops its own reference to the transaction. The helper
 * prints one line of JSON saying, for each case, whether the transaction was
 * collected and what the kept cell reads afterwards.
 */

import { Identity } from "@commonfabric/identity";
import { getTopFrame, popFrame, pushFrame } from "../src/builder/pattern.ts";
import type { Cell } from "../src/cell.ts";
import { createQueryResultProxy } from "../src/query-result-proxy.ts";
import { Runtime } from "../src/runtime.ts";
import { StorageManager } from "../src/storage/cache.deno.ts";
import type { IExtendedStorageTransaction } from "../src/storage/interface.ts";
import { EmulatedStorageManager } from "../src/storage/v2-emulate.ts";
import { newSharedServer } from "./memory-v2-test-utils.ts";
import {
  createTrustedBuilder,
  trustPattern,
} from "./support/trusted-builder.ts";

const gc = (globalThis as { gc?: () => void }).gc;
if (!gc) throw new Error("run with --v8-flags=--expose-gc");

const signer = await Identity.fromPassphrase("committed-transaction-release");
const space = signer.did();

const server = newSharedServer({ subscriptionRefreshDelayMs: 0 });
const storage = EmulatedStorageManager.connectTo(server, { as: signer });
const runtime = new Runtime({
  apiUrl: new URL(import.meta.url),
  storageManager: storage,
});

// A serving runtime with server execution, which starts a piece whose pattern
// takes a session-scoped argument with an action that initializes it.
const servingStorage = StorageManager.emulate({ as: signer });
const servingRuntime = new Runtime({
  apiUrl: new URL(import.meta.url),
  storageManager: servingStorage,
  servingPosture: true,
  experimental: { serverExecution: true },
});

/** Commits `tx`, and throws if the commit failed. */
const commit = async (tx: IExtendedStorageTransaction) => {
  const { error } = await tx.commit().settled;
  if (error) throw new Error(`The commit failed: ${error.message}`);
};

/**
 * Crosses a task boundary and forces a collection. A `WeakRef` target reached
 * in a turn survives that turn whatever holds it. This is an event-loop yield,
 * not a wait.
 */
const collect = async () => {
  await new Promise((resolve) => setTimeout(resolve, 0));
  gc();
  gc();
};

try {
  // Each transaction lives only in the frame of a function that has returned,
  // which keeps a suspended async frame's temporaries from holding it.

  // A cell made in a transaction.
  const made = await (async () => {
    const tx = runtime.edit();
    const cell = runtime.getCell<number>(space, "made", undefined, tx);
    cell.set(1);
    await commit(tx);
    return { cell, transaction: new WeakRef(tx) };
  })();

  // A cell made with no transaction under a frame carrying one, as a cell a
  // handler makes is.
  const underFrame = await (async () => {
    const tx = runtime.edit();
    const frame = pushFrame({ runtime, tx, space, cause: "under frame" });
    let cell: Cell<number>;
    try {
      cell = runtime.getCell<number>(space, "under frame");
    } finally {
      popFrame(frame);
    }
    cell.withTx(tx).set(2);
    await commit(tx);
    return { cell, transaction: new WeakRef(tx) };
  })();

  // A query result taken from a cell before its transaction commits.
  const queried = await (async () => {
    const tx = runtime.edit();
    const cell = runtime.getCell<{ n: number }>(
      space,
      "queried",
      undefined,
      tx,
    );
    cell.set({ n: 3 });
    const result = cell.getAsQueryResult();
    await commit(tx);
    return { result, transaction: new WeakRef(tx) };
  })();

  // A query result taken through the transaction itself, while a cell bound
  // to the same transaction lives, as `schema.ts` takes one.
  const queriedRaw = await (async () => {
    const tx = runtime.edit();
    const cell = runtime.getCell<{ n: number }>(
      space,
      "queried raw",
      undefined,
      tx,
    );
    cell.set({ n: 6 });
    const result = createQueryResultProxy<{ n: number }>(
      runtime,
      tx,
      cell.getAsNormalizedFullLink(),
    );
    await commit(tx);
    return { cell, result, transaction: new WeakRef(tx) };
  })();

  // A piece started in a transaction, with its result cell made in it, which
  // the runner keeps for as long as the piece runs.
  const started = await (async () => {
    const { pattern, lift } = createTrustedBuilder(runtime).commonfabric;
    const doubled = pattern<{ n: number }>(({ n }) =>
      lift((n: number) => n * 2, { type: "number" }, { type: "number" })(n)
    );
    const tx = runtime.edit();
    const piece = runtime.run(
      tx,
      doubled,
      { n: 2 },
      runtime.getCell<number>(space, "started", undefined, tx),
    );
    runtime.prepareTxForCommit(tx);
    await commit(tx);
    return { piece, transaction: new WeakRef(tx) };
  })();
  const pieceValue = await started.piece.pull();

  // A cell a handler makes, whose frame carries the handler's transaction
  // both as its own and as its `unsafe_binding`'s.
  const handled: { cell?: Cell<number>; transaction?: WeakRef<object> } = {};
  await (async () => {
    const { Writable, handler, pattern } =
      createTrustedBuilder(runtime).commonfabric;
    const bump = handler(
      { type: "object", properties: {} },
      {
        type: "object",
        properties: { count: { type: "number", asCell: ["cell"] } },
        required: ["count"],
      },
      (_event, { count }) => {
        handled.transaction ??= new WeakRef(getTopFrame()!.tx!);
        handled.cell ??= Writable.of(5);
        count.set(count.get() + 1);
      },
    );
    const counter = pattern(() => {
      const count = Writable.of(0);
      return { count, bump: bump({ count }) };
    });
    const tx = runtime.edit();
    const piece = runtime.run(
      tx,
      counter,
      {},
      runtime.getCell<{ count: number; bump: unknown }>(
        space,
        "handled",
        undefined,
        tx,
      ),
    );
    runtime.prepareTxForCommit(tx);
    await commit(tx);
    await piece.pull();
    piece.key("bump").send({});
    await runtime.settled();
  })();

  // A piece a serving runtime started in a transaction, whose pattern takes a
  // session-scoped argument, while the piece runs.
  const scopedInput = await (async () => {
    const scaling = trustPattern(servingRuntime, {
      argumentSchema: {
        type: "object",
        properties: {
          value: { type: "number" },
          draft: {
            type: "number",
            default: 0,
            asCell: [{ kind: "cell", scope: "session" }],
          },
        },
      },
      resultSchema: {
        type: "object",
        properties: { doubled: { type: "number" } },
      },
      result: { doubled: { $alias: { partialCause: "out", path: [] } } },
      nodes: [{
        module: {
          type: "javascript",
          implementation: (value: number) => value * 2,
        },
        inputs: { $alias: { cell: "argument", path: ["value"] } },
        outputs: { $alias: { partialCause: "out", path: [] } },
      }],
    });
    const tx = servingRuntime.edit();
    const piece = servingRuntime.run(
      tx,
      scaling,
      { value: 3 },
      servingRuntime.getCell<{ doubled: number }>(
        space,
        "scoped input",
        undefined,
        tx,
      ),
    );
    await commit(tx);
    return { piece, transaction: new WeakRef(tx) };
  })();
  const scopedInputValue = await scopedInput.piece.pull();
  await servingRuntime.idle();

  await runtime.idle();
  await storage.synced();

  await collect();

  console.log(JSON.stringify({
    made: {
      collected: made.transaction.deref() === undefined,
      value: made.cell.get(),
    },
    underFrame: {
      collected: underFrame.transaction.deref() === undefined,
      value: underFrame.cell.get(),
    },
    queried: {
      collected: queried.transaction.deref() === undefined,
      value: queried.result.n,
    },
    queriedRaw: {
      collected: queriedRaw.transaction.deref() === undefined,
      value: queriedRaw.result.n,
      cellValue: queriedRaw.cell.get()?.n,
    },
    handled: {
      collected: handled.transaction?.deref() === undefined,
      value: handled.cell?.get(),
    },
    scopedInput: {
      collected: scopedInput.transaction.deref() === undefined,
      running: servingRuntime.runner.isRunning(scopedInput.piece),
      value: scopedInputValue,
    },
    started: {
      collected: started.transaction.deref() === undefined,
      running: runtime.runner.isRunning(started.piece),
      value: pieceValue,
    },
  }));
} finally {
  await servingRuntime.dispose();
  await servingStorage.close();
  await runtime.dispose();
  await storage.close();
  await server.close();
}
