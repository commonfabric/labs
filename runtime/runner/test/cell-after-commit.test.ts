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
import { type BackToCellInternals, toCell } from "../src/back-to-cell.ts";
import { popFrame, pushFrame } from "../src/builder/pattern.ts";
import {
  assertCellNotCommitted,
  type Cell,
  cellBinding,
  CellImpl,
  cellScopeKeyIdentity,
  cellTx,
  cellUsesLocalReads,
} from "../src/cell.ts";
import { rawMetaWriteAuthorization } from "../src/meta-seam.ts";
import { Runtime } from "../src/runtime.ts";
import type { IExtendedStorageTransaction } from "../src/storage/interface.ts";
import { restrictToLocalReads } from "../src/storage/local-read-policy.ts";
import { createTrustedBuilder } from "./support/trusted-builder.ts";

const signer = await Identity.fromPassphrase("cell after commit");
const space = signer.did();

type Value = { a: number; list: number[] };

const schema = {
  type: "object",
  properties: {
    a: { type: "number" },
    list: { type: "array", items: { type: "number" } },
  },
} as const;

describe("cell-after-commit", () => {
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

  /** What a write through a committed transaction throws. */
  const complete = "Transaction is complete";

  /** Returns the name of the error `write` throws. */
  const errorNameOf = (write: () => unknown) => {
    try {
      write();
    } catch (error) {
      return (error as Error).name;
    }
    return undefined;
  };

  /** Commits `tx`, and throws if the commit failed. */
  const commit = async (tx: IExtendedStorageTransaction) => {
    const { error } = await tx.commit().settled;
    if (error) throw new Error(`The commit failed: ${error.message}`);
  };

  /**
   * Returns a cell made in a transaction that set it to `value` and has
   * committed.
   */
  const committedCell = async (cause: string, value: Value) => {
    const tx = runtime.edit();
    const cell = runtime.getCell<Value>(space, cause, schema, tx);
    cell.set(value);
    await commit(tx);
    return cell;
  };

  /** Writes `value` to `cell` in a transaction of its own. */
  const write = async (cell: Cell<Value>, value: Value) => {
    const tx = runtime.edit();
    cell.withTx(tx).set(value);
    await commit(tx);
  };

  describe("reads", () => {
    it("returns what was written after the commit", async () => {
      const cell = await committedCell("reads", { a: 1, list: [1] });
      await write(cell, { a: 2, list: [1, 2] });

      expect(cell.get()).toEqual({ a: 2, list: [1, 2] });
      expect(cell.sample()).toEqual({ a: 2, list: [1, 2] });
      expect(cell.key("a").get()).toBe(2);
      expect(cell.asSchema({ type: "object" }).get()).toEqual({
        a: 2,
        list: [1, 2],
      });
      expect(cell.getRaw()).toEqual({ a: 2, list: [1, 2] });
      expect(cell.resolveAsCell().get()).toEqual({ a: 2, list: [1, 2] });
    });

    it("returns what was written after the commit through a child taken before it", async () => {
      const tx = runtime.edit();
      const cell = runtime.getCell<Value>(space, "child", schema, tx);
      cell.set({ a: 1, list: [1] });
      const child = cell.key("a");
      await commit(tx);
      await write(cell, { a: 3, list: [] });

      expect(child.get()).toBe(3);
    });

    it("returns the cell's link and schema as before the commit", async () => {
      const tx = runtime.edit();
      const cell = runtime.getCell<Value>(space, "link", schema, tx);
      cell.set({ a: 1, list: [] });
      const link = cell.getAsNormalizedFullLink();
      await commit(tx);

      expect(cell.getAsNormalizedFullLink()).toEqual(link);
      expect(cell.schema).toEqual(schema);
      expect(cell.space).toBe(space);
      expect(cell.equals(cell.withTx())).toBe(true);
    });

    it("returns current values through a query result taken after the commit", async () => {
      const cell = await committedCell("query result", { a: 1, list: [1] });
      const result = cell.getAsQueryResult();
      expect(result.a).toBe(1);
      const list = result.list;

      await write(cell, { a: 4, list: [1, 4] });

      expect(result.a).toBe(4);
      expect(result.list[1]).toBe(4);
      expect(list[1]).toBe(4);
    });

    it("returns current values through a query result taken before the commit", async () => {
      const tx = runtime.edit();
      const cell = runtime.getCell<Value>(space, "early result", schema, tx);
      cell.set({ a: 1, list: [] });
      const result = cell.getAsQueryResult();
      await commit(tx);

      await write(cell, { a: 5, list: [] });

      expect(result.a).toBe(5);
    });

    it("returns the same query result before and after the commit", async () => {
      const tx = runtime.edit();
      const cell = runtime.getCell<Value>(space, "same result", schema, tx);
      cell.set({ a: 1, list: [] });
      const before = cell.getAsQueryResult();
      await commit(tx);

      expect(cell.getAsQueryResult()).toBe(before);
    });

    it("sends a sink each value written after the commit", async () => {
      const cell = await committedCell("sink", { a: 1, list: [] });
      const seen: number[] = [];
      const cancel = cell.key("a").sink((value) => {
        seen.push(value);
      });
      await write(cell, { a: 6, list: [] });
      await runtime.idle();
      cancel();

      expect(seen).toEqual([1, 6]);
      expect(await cell.key("a").pull()).toBe(6);
    });
  });

  describe("writes", () => {
    it("throws as a write through a committed transaction does", async () => {
      const cell = await committedCell("writes", { a: 1, list: [1] });

      expect(() => cell.set({ a: 2, list: [] })).toThrow(complete);
      expect(errorNameOf(() => cell.set({ a: 2, list: [] }))).toBe(
        "StorageTransactionCompleteError",
      );
      expect(() => cell.key("a").set(2)).toThrow(complete);
      expect(() => cell.update({ a: 2 })).toThrow(complete);
      expect(() => cell.key("list").push(2)).toThrow(complete);
      expect(() => cell.setRaw({ a: 2, list: [] })).toThrow(complete);
      expect(() => cell.setMetaRaw("slug", "x", rawMetaWriteAuthorization))
        .toThrow(complete);
      expect(cell.get()).toEqual({ a: 1, list: [1] });
    });

    it("throws as a write through a committed transaction does, for cells this cell makes after the commit", async () => {
      const cell = await committedCell("made after", { a: 1, list: [1] });
      const minted = (cell.getAsQueryResult() as unknown as BackToCellInternals)
        [toCell]() as Cell<Value>;

      expect(() => cell.resolveAsCell().set({ a: 2, list: [] })).toThrow(
        complete,
      );
      expect(() => cell.key("list").elementById("x").set(2)).toThrow(complete);
      expect(() => minted.set({ a: 2, list: [] })).toThrow(complete);
    });

    it("writes through a transaction given to `withTx()`", async () => {
      const cell = await committedCell("with tx", { a: 1, list: [] });
      await write(cell, { a: 7, list: [7] });

      expect(cell.get()).toEqual({ a: 7, list: [7] });
    });
  });

  describe("sends", () => {
    it("runs the handler of an event sent through a result cell after the commit", async () => {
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
          count.set(count.get() + 1);
        },
      );
      const Counter = pattern(() => {
        const count = Writable.of(0);
        return { count, bump: bump({ count }) };
      });
      const tx = runtime.edit();
      const result = runtime.run(
        tx,
        Counter,
        {},
        runtime.getCell<{ count: number; bump: unknown }>(
          space,
          "sends",
          undefined,
          tx,
        ),
      );
      await commit(tx);
      await result.pull();

      result.key("bump").send({});
      await runtime.settled();

      expect(cellTx(result)).toBeUndefined();
      expect(await result.key("count").pull()).toBe(1);
    });
  });

  describe("cellTx()", () => {
    it("returns the transaction while it is open, and `undefined` once it has committed", async () => {
      const tx = runtime.edit();
      const cell = runtime.getCell<number>(space, "cellTx", undefined, tx);
      cell.set(1);
      expect(cellTx(cell)).toBe(tx);

      await commit(tx);

      expect(cellTx(cell)).toBeUndefined();
    });

    it("returns a read-only transaction for as long as the cell lives", () => {
      const tx = runtime.readTx();
      const cell = runtime.getCell<number>(space, "read only", undefined, tx);

      expect(cellTx(cell)).toBe(tx);
    });

    it("returns a transaction whose commit failed", async () => {
      const tx = runtime.edit();
      const cell = runtime.getCell<number>(space, "failed", undefined, tx);
      tx.abort("the test aborts it");
      await tx.commit().settled;

      expect(cellTx(cell)).toBe(tx);
      expect(cellTx(cell)?.status().status).toBe("error");
    });
  });

  describe("cellBinding()", () => {
    it("returns the same binding before and after the commit", async () => {
      const tx = runtime.edit();
      const cell = runtime.getCell<number>(space, "binding", undefined, tx);
      cell.set(1);
      const before = cellBinding(cell);

      await commit(tx);

      expect(cellBinding(cell)).toBe(before);
      expect(cellBinding(cell.key("x" as never))).toBe(before);
    });

    it("returns a binding that a cell made from it after the commit writes through as the original does", async () => {
      const identity = { principal: signer.did() } as ScopeKeyIdentity;
      const tx = runtime.edit();
      tx.tx.scopeKeyIdentity = identity;
      const cell = runtime.getCell<number>(space, "rebound", undefined, tx);
      cell.set(1);
      await commit(tx);

      const rebound = runtime.getCellFromLink<number>(
        cell.getAsNormalizedFullLink(),
        undefined,
        cellBinding(cell),
      );

      expect(errorNameOf(() => rebound.set(2))).toBe(
        "StorageTransactionCompleteError",
      );
      expect(cellScopeKeyIdentity(rebound)).toEqual(identity);
      expect(rebound.get()).toBe(1);
    });

    it("returns a read-only transaction itself", () => {
      const tx = runtime.readTx();

      expect(cellBinding(runtime.getCell(space, "read", undefined, tx)))
        .toBe(tx);
      expect(cellBinding(runtime.getCell(space, "none"))).toBeUndefined();
    });
  });

  describe("assertCellNotCommitted()", () => {
    it("throws as a write through a committed transaction does, once the cell's transaction has committed", async () => {
      const tx = runtime.edit();
      const cell = runtime.getCell<number>(space, "assert", undefined, tx);
      cell.set(1);
      expect(() => assertCellNotCommitted(cell)).not.toThrow();

      await commit(tx);

      expect(errorNameOf(() => assertCellNotCommitted(cell))).toBe(
        "StorageTransactionCompleteError",
      );
    });

    it("returns for a cell bound to no transaction or a read-only one", () => {
      expect(() => assertCellNotCommitted(runtime.getCell(space, "none")))
        .not.toThrow();
      expect(() =>
        assertCellNotCommitted(
          runtime.getCell(space, "read", undefined, runtime.readTx()),
        )
      ).not.toThrow();
    });
  });

  describe("cellScopeKeyIdentity()", () => {
    it("returns the identity the transaction read as, before and after its commit", async () => {
      const identity = { principal: signer.did() } as ScopeKeyIdentity;
      const tx = runtime.edit();
      tx.tx.scopeKeyIdentity = identity;
      const cell = runtime.getCell<number>(space, "identity", undefined, tx);
      cell.set(1);
      expect(cellScopeKeyIdentity(cell)).toEqual(identity);

      await commit(tx);

      expect(cellScopeKeyIdentity(cell)).toEqual(identity);
      expect(cellScopeKeyIdentity(cell.key("x" as never))).toEqual(identity);
    });

    it("returns `undefined` for a cell with no transaction", () => {
      expect(cellScopeKeyIdentity(runtime.getCell(space, "none")))
        .toBeUndefined();
    });
  });

  describe("cellUsesLocalReads()", () => {
    it("returns whether the transaction's reads were restricted, after its commit", async () => {
      const restricted = runtime.edit();
      restrictToLocalReads(restricted.tx);
      const local = runtime.getCell<number>(
        space,
        "local",
        undefined,
        restricted,
      );
      const open = runtime.edit();
      const other = runtime.getCell<number>(space, "other", undefined, open);
      other.set(1);

      await commit(restricted);
      await commit(open);

      expect(cellTx(local)).toBeUndefined();
      expect(cellUsesLocalReads(local)).toBe(true);
      expect(cellUsesLocalReads(other)).toBe(false);
    });
  });

  describe("a cell made under a frame", () => {
    /**
     * Returns the ids of two cells made with no cause under a handler frame
     * carrying a transaction: the first taken before the transaction commits,
     * and the second after it commits when `late`.
     */
    const ids = async (late: boolean) => {
      const tx = runtime.edit();
      const frame = pushFrame({
        runtime,
        tx,
        space,
        cause: { handler: "frame ids" },
        inHandler: true,
      });
      let first: CellImpl<number>;
      let second: CellImpl<number>;
      try {
        first = new CellImpl<number>(runtime, undefined);
        second = new CellImpl<number>(runtime, undefined);
      } finally {
        popFrame(frame);
      }
      const firstId = first.getAsNormalizedFullLink().id;
      if (!late) second.getAsNormalizedFullLink();
      first.withTx(tx).set(1);
      await commit(tx);
      return [firstId, second.getAsNormalizedFullLink().id];
    };

    it("derives its id from the frame after the commit as before it", async () => {
      const early = await ids(false);
      const late = await ids(true);

      expect(late).toEqual(early);
      expect(late[0]).not.toBe(late[1]);
    });
  });
});
