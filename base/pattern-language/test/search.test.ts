import { nearest, searchText, toVector } from "@commonfabric/pattern-language";
import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { tokenize } from "../src/tokenizer.ts";

describe("Search reference", () => {
  it("normalizes and folds tokens with spans in original UTF-16 coordinates", () => {
    expect(tokenize("É cafe\u0301 ß 𐐀 中あカ กข \ud800")).toEqual([
      { term: "e", start: 0, end: 1 },
      { term: "cafe", start: 2, end: 7 },
      { term: "ss", start: 8, end: 9 },
      { term: "𐐨", start: 10, end: 12 },
      { term: "中", start: 13, end: 14 },
      { term: "あ", start: 14, end: 15 },
      { term: "カ", start: 15, end: 16 },
      { term: "ก", start: 17, end: 18 },
      { term: "ข", start: 18, end: 19 },
    ]);
    expect(tokenize("가\ufb03")).toEqual([
      { term: "가ffi", start: 0, end: 2 },
    ]);
  });

  it("treats punctuation as text and keeps input order for equal scores", () => {
    const rows = [
      { title: "Café!" },
      { title: "cafe\u0301?" },
      { title: "tea" },
    ];
    const results = searchText(rows, '"cafe"*', {
      fields: (row) => [row.title],
    });
    expect(results.map(({ row }) => row)).toEqual(rows.slice(0, 2));
    expect(results[0].row).toBe(rows[0]);
    expect(results.map(({ score }) => score)).toEqual([
      0.4700036292457356,
      0.4700036292457356,
    ]);
    expect(results.map(({ spans }) => spans)).toEqual([
      [{ field: 0, start: 0, end: 4 }],
      [{ field: 0, start: 0, end: 5 }],
    ]);
    expect(searchText(rows, '"*"', { fields: (row) => [row.title] })).toEqual(
      [],
    );
  });

  it("uses field weights, explicit any matching, and the final term's prefix", () => {
    const rows = [
      { title: "cafe", body: "teapot" },
      { title: "teas", body: "cafe" },
      { title: "castle", body: "tea" },
      { title: "", body: "" },
    ];
    const fields = (row: typeof rows[number]) => [row.title, row.body];
    const ranked = searchText(rows, "ca tea", {
      fields,
      weights: [1, 4],
      match: "any",
      prefix: true,
    });
    expect(ranked.map(({ row }) => row)).toEqual([rows[0], rows[2], rows[1]]);
    expect(searchText(rows, "ca tea", { fields, prefix: true })).toEqual([]);
    expect(
      searchText(rows, "cafe tea", { fields, prefix: true }).map(({ row }) =>
        row
      ),
    ).toEqual([rows[0], rows[1]]);
  });

  it("rounds vectors once, excludes missing and dimension-mismatched keys, and preserves equal-rank order", () => {
    const rows = [
      { key: toVector([1 + 2 ** -26, 2]) },
      { key: undefined },
      { key: toVector([1, 2, 3]) },
      { key: toVector([1, 2]) },
      { key: toVector([4, 6]) },
    ];
    expect(
      nearest(rows, (row) => row.key, toVector([1, 2]), {
        metric: "euclidean",
      }),
    )
      .toEqual([
        { row: rows[0], distance: 0 },
        { row: rows[3], distance: 0 },
        { row: rows[4], distance: 5 },
      ]);
    expect(nearest(rows, (row) => row.key, undefined)).toEqual([]);
  });

  it("excludes zero norms from cosine search and faults for nonfinite components", () => {
    const rows = [[0, 0], [1, 0], [0, 1], [-1, 0]].map(toVector);
    const key = (row: typeof rows[number]) => row;
    expect(nearest(rows, key, rows[0])).toEqual([]);
    expect(nearest(rows, key, rows[1]).map(({ distance }) => distance)).toEqual(
      [
        0,
        1,
        2,
      ],
    );
    expect(() => toVector([NaN])).toThrow(RangeError);
    expect(() => toVector([Infinity])).toThrow(RangeError);
    expect(() => toVector([1e39])).toThrow(RangeError);
  });
});
