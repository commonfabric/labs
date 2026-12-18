import { expect } from "@std/expect";

import type { FabricValue } from "@commonfabric/data-model";
import { Identity } from "@commonfabric/identity";
import { describe, it } from "@commonfabric/test-support/test";

import { Runtime } from "../src/runtime.ts";
import { StorageManager } from "../src/storage/cache.deno.ts";
import type { WrittenDocument } from "../src/storage/interface.ts";

const signer = await Identity.fromPassphrase("transaction-written-document");

/**
 * What `getWrittenDocument()` returns for a document that holds `stored`,
 * once a transaction has made `writes` to it.
 */
async function written(
  stored: FabricValue,
  writes: (set: (path: string[], value: FabricValue) => void) => void,
): Promise<WrittenDocument | undefined> {
  const storageManager = StorageManager.emulate({ as: signer });
  const runtime = new Runtime({
    apiUrl: new URL("https://example.com"),
    storageManager,
  });
  try {
    if (stored !== undefined) {
      const seed = runtime.edit();
      runtime.getCell<FabricValue>(signer.did(), "document", undefined, seed)
        .setRaw(stored);
      expect((await seed.commit().settled).error).toBeUndefined();
    }
    const tx = runtime.edit();
    try {
      const address = runtime.getCell(signer.did(), "document", undefined, tx)
        .getAsNormalizedFullLink();
      writes((path, value) =>
        tx.writeValueOrThrow({ ...address, path }, value)
      );
      return tx.getWrittenDocument?.(address);
    } finally {
      tx.abort();
    }
  } finally {
    await runtime.dispose();
    await storageManager.close();
  }
}

describe("getWrittenDocument()", () => {
  it("returns `undefined` for a document the transaction has not written", async () => {
    expect(await written({ a: 1 }, () => {})).toBeUndefined();
  });

  it("returns the stored document and the one a write leaves", async () => {
    expect(await written({ a: 1 }, (set) => set(["a"], 2))).toEqual({
      before: { value: { a: 1 } },
      after: { value: { a: 2 } },
    });
  });

  it("returns the stored document as `before` after more than one write", async () => {
    expect(
      await written({ a: 1, list: ["x"] }, (set) => {
        set([], { a: 1, list: ["y"] });
        set(["list"], ["y", "z"]);
        set([], { a: 1, list: ["x"] });
        set(["list"], ["y"]);
      }),
    ).toEqual({
      before: { value: { a: 1, list: ["x"] } },
      after: { value: { a: 1, list: ["y"] } },
    });
  });

  it("returns no `before` for a document the transaction creates", async () => {
    expect(await written(undefined, (set) => set([], { a: 1 }))).toEqual({
      before: undefined,
      after: { value: { a: 1 } },
    });
  });
});
