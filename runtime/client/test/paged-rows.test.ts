import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";

import { DirectoryBusy, pagedRows, RowUnavailable } from "../src/driver/mod.ts";
import type { Bytes } from "../src/protocol/mod.ts";

/** Reads a list as the server sends it, one page of `count` rows at a time. */
function reader(
  rows: number[],
  count: number,
  change?: (read: number) => void,
) {
  const cursors: number[] = [];
  const id = (n: number) => n.toString(16).padStart(64, "0");
  const read = (cursor: Bytes) => {
    change?.(cursors.length);
    const after = cursor.length ? cursor[31] : 0;
    cursors.push(after);
    if (after && !rows.includes(after)) {
      return Promise.reject(new RowUnavailable("View unavailable"));
    }
    const start = after ? rows.indexOf(after) + 1 : 0;
    const page = rows.slice(start, start + count);
    return Promise.resolve({
      hasMore: start + count < rows.length,
      edits: page.flatMap((n, at) => [
        { kind: "place" as const, id: id(n), at },
        { kind: "update" as const, id: id(n), fields: new Map() },
      ]),
    });
  };
  const all = async () => {
    const ids: number[] = [];
    for await (const row of pagedRows(read)) ids.push(parseInt(row.id, 16));
    return ids;
  };
  return { all, cursors };
}

describe("pagedRows()", () => {
  it("yields every row once, in the order of the pages", async () => {
    const { all, cursors } = reader([5, 3, 1, 4, 2], 2);
    expect(await all()).toEqual([5, 3, 1, 4, 2]);
    expect(cursors).toEqual([0, 3, 4]);
  });

  it("goes on from an earlier row if the last one was removed", async () => {
    const rows = [1, 2, 3, 4, 5, 6];
    const { all, cursors } = reader(rows, 3, (read) => {
      if (read === 1) rows.splice(2, 1);
    });
    expect(await all()).toEqual([1, 2, 3, 4, 5, 6]);
    expect(cursors).toEqual([0, 3, 2]);
  });

  it("starts again if all the rows that it read were removed", async () => {
    const rows = [1, 2, 3, 4, 5, 6];
    const { all, cursors } = reader(rows, 4, (read) => {
      if (read === 1) rows.splice(0, 4, 7);
    });
    expect(await all()).toEqual([1, 2, 3, 4, 7, 5, 6]);
    expect(cursors).toEqual([0, 4, 3, 1, 0]);
  });

  it("passes on other failures and a refusal of the first page", async () => {
    for (const error of [new RowUnavailable("Gone"), new DirectoryBusy()]) {
      const rows = pagedRows(() => Promise.reject(error));
      await expect(rows.next()).rejects.toBe(error);
    }
  });

  it("stops if a page says that there are more and repeats the last one", async () => {
    const edits = [
      { kind: "place" as const, id: "01", at: 0 },
      { kind: "update" as const, id: "01", fields: new Map() },
    ];
    for (const page of [edits, []]) {
      const rows = pagedRows(() =>
        Promise.resolve({ hasMore: true, edits: page })
      );
      await expect(Array.fromAsync(rows)).rejects.toThrow("Incomplete");
    }
  });
});
