/**
 * Helper for `view-render-walk-release.test.ts`. Runs in its own process so
 * that it can force a collection (`--v8-flags=--expose-gc`) and cross a real
 * task boundary, which a `WeakRef` needs before it can report its target
 * collected; the package's fake-clock preload would freeze that boundary.
 *
 * It walks a small rendered tree twice and prints one line of JSON. The first
 * walk is the process's first, and its memo is let go of at once:
 * `firstWalkCollected` says whether the memo was collected. The second walk's
 * memo is kept: `walked` is how many cells it holds, `transactions` how many
 * transactions that walk read through, and `transactionsCollected` whether
 * every one of them was collected while the memo lives.
 */

import { Identity } from "@commonfabric/identity";

import { Runtime } from "../src/runtime.ts";
import { StorageManager } from "../src/storage/cache.deno.ts";
import {
  collectViewRenderReads,
  ViewRenderWalkMemo,
} from "../src/view-render-reads.ts";

const gc = (globalThis as { gc?: () => void }).gc;
if (!gc) throw new Error("run with --v8-flags=--expose-gc");

const signer = await Identity.fromPassphrase("view render walk release gc");
const space = signer.did();
const runtime = new Runtime({
  apiUrl: new URL(import.meta.url),
  storageManager: StorageManager.emulate({ as: signer }),
});

/**
 * Lets the reads a walk started settle, crosses a task boundary, which a
 * `WeakRef` target reached in a turn needs before it can be collected, and
 * collects. The boundary is an event-loop yield, not a wait.
 */
const settleAndCollect = async () => {
  await runtime.storageManager.synced();
  await runtime.idle();
  await new Promise((resolve) => setTimeout(resolve, 0));
  gc();
  gc();
};

try {
  const root = runtime.getCell(space, "root", undefined);
  const rows = [0, 1, 2].map((index) => ({
    row: runtime.getCell(space, `row ${index}`, undefined),
    label: runtime.getCell(space, `label ${index}`, undefined),
  }));
  await runtime.editWithRetry((tx) => {
    for (const [index, { row, label }] of rows.entries()) {
      label.withTx(tx).set(`label ${index}`);
      row.withTx(tx).set({
        $UI: {
          type: "vnode",
          name: "div",
          props: { title: label },
          children: [label],
        },
      });
    }
    root.withTx(tx).set({
      $UI: {
        type: "vnode",
        name: "div",
        props: {},
        children: rows.map(({ row }) => row),
      },
    });
  });
  await runtime.storageManager.synced();
  const view = {
    id: "view",
    revision: 0,
    mode: "speculate" as const,
    componentContractVersion: "1",
    query: {
      roots: [{
        id: root.getAsNormalizedFullLink().id,
        selector: { path: [] },
      }],
    },
  };

  // The memo lives only in the frame of a function that has returned.
  const first = (() => {
    const memo = new ViewRenderWalkMemo(runtime.scopeKeyIdentity);
    collectViewRenderReads(
      runtime,
      space,
      view,
      runtime.scopeKeyIdentity,
      memo,
    );
    return new WeakRef(memo);
  })();
  await settleAndCollect();

  const second = (() => {
    const transactions: WeakRef<object>[] = [];
    const readTx = runtime.readTx.bind(runtime);
    runtime.readTx = (tx) => {
      const made = readTx(tx);
      transactions.push(new WeakRef(made));
      return made;
    };
    const memo = new ViewRenderWalkMemo(runtime.scopeKeyIdentity);
    try {
      collectViewRenderReads(
        runtime,
        space,
        view,
        runtime.scopeKeyIdentity,
        memo,
      );
    } finally {
      runtime.readTx = readTx;
    }
    return { memo, transactions };
  })();
  await settleAndCollect();

  console.log(JSON.stringify({
    firstWalkCollected: first.deref() === undefined,
    // Reading the memo here keeps it live through the collection above.
    walked: second.memo.accessForTestingOnly.size,
    transactions: second.transactions.length,
    transactionsCollected: second.transactions.every((transaction) =>
      transaction.deref() === undefined
    ),
  }));
} finally {
  await runtime.dispose();
}
