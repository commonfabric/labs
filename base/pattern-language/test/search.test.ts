import {
  embed,
  nearest,
  searchText,
  toVector,
} from "@commonfabric/pattern-language";
import {
  createEmbedForTestingOnly,
} from "@commonfabric/pattern-language/for-testing-only";
import { withPlainEvalIntegrity } from "@commonfabric/pattern-language/plain-eval";
import { describe, it } from "@commonfabric/test-support/test";

import { expect } from "@std/expect";

import { searchLog } from "../src/search-log.ts";
import { tokenize } from "../src/tokenizer.ts";
import vectors from "./vectors/search.json" with { type: "json" };

function vectorText(value: unknown): string {
  if (typeof value === "string") return value;
  if (
    value && typeof value === "object" && "utf16" in value &&
    Array.isArray(value.utf16)
  ) {
    return value.utf16.map((unit: number) => String.fromCharCode(unit)).join(
      "",
    );
  }
  throw new TypeError("Expected a shared text vector");
}

function binary64(number: number): { f64: string } {
  const bits = new DataView(new ArrayBuffer(8));
  bits.setFloat64(0, number);
  return { f64: bits.getBigUint64(0).toString(16).padStart(16, "0") };
}

describe("Search reference", () => {
  it("bounds scores by entry number and breaks equal scores by input order", () => {
    const rows = Array.from({ length: 10_005 }, (_, i) => i);
    const fields = (i: number) => [i < 5 ? "common rare" : "common other"];
    const all = searchText(rows, "common", { fields });
    expect(all.length).toBe(1_000);
    expect(all.slice(1_000)).toEqual([]);
    expect(all[0].row).toBe(5);
    const any = searchText(rows, "common rare", { fields, match: "any" });
    expect(any.slice(0, 5).map((hit) => hit.row)).toEqual([0, 1, 2, 3, 4]);
    const guard = Object.assign(() => true, {
      searchNumber: (row: unknown) => BigInt(rows.length - Number(row)),
    });
    const moved = withPlainEvalIntegrity(
      guard,
      () => searchText(rows, "common", { fields }),
    );
    expect(moved[0].row).toBe(0);
    expect(moved[999].row).toBe(999);
  });

  it("matches the operation library's tokenizer and BM25 vectors bit for bit", () => {
    for (const { operation, inputs, output } of vectors.cases) {
      if (operation === "tokenize") {
        expect(
          tokenize(vectorText(inputs[0])).map(({ term, start, end }) => ({
            term,
            start: binary64(start),
            end: binary64(end),
          })),
        ).toEqual(output);
      }
      if (operation === "searchText") {
        const [rows, query, options] = inputs as [
          { id: string; fields: string[] }[],
          string,
          {
            match?: "any" | "all";
            prefix?: boolean;
            weights?: { f64: string }[];
          },
        ];
        const weights = options.weights?.map(({ f64 }) => {
          const bits = new DataView(new ArrayBuffer(8));
          bits.setBigUint64(0, BigInt(`0x${f64}`));
          return bits.getFloat64(0);
        });
        const hits = searchText(rows, query, {
          ...options,
          fields: (row) => row.fields,
          weights,
        });
        expect(hits.map(({ row, score, spans }) => ({
          row: row.id,
          score: binary64(score),
          spans: spans.map(({ field, start, end }) => ({
            field: binary64(field),
            start: binary64(start),
            end: binary64(end),
          })),
        }))).toEqual(output);
      }
    }
  });

  describe("searchLog()", () => {
    it("computes the logarithm of exact powers of two", () => {
      expect([1, 2, 8].map(searchLog)).toEqual([
        0,
        0.6931471805599453,
        2.0794415416798357,
      ]);
    });

    it("distinguishes representable inputs immediately around powers of two", () => {
      expect([
        searchLog(1 + Number.EPSILON),
        searchLog(2 - Number.EPSILON),
        searchLog(2 + 2 * Number.EPSILON),
      ]).toEqual([
        2.2204460492503128e-16,
        0.6931471805599452,
        0.6931471805599455,
      ]);
    });

    it("computes logarithms for arguments away from powers of two", () => {
      expect([1.25, 1.3984375, 4.25, 5.59375].map(searchLog)).toEqual([
        0.22314355131420976,
        0.3353555419211378,
        1.4469189829363254,
        1.7216499030410284,
      ]);
    });
  });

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

  it("keeps the exact term when it also appears as the trailing prefix", () => {
    const rows = [{ text: "teapot" }, { text: "tea" }, { text: "tea teapot" }];
    const fields = (row: typeof rows[number]) => [row.text];
    const results = searchText(rows, "tea tea", { fields, prefix: true });
    expect(results.map(({ row }) => row.text).toSorted()).toEqual([
      "tea",
      "tea teapot",
    ]);
    expect(results.find(({ row }) => row === rows[1])?.spans).toEqual([
      { field: 0, start: 0, end: 3 },
    ]);
    const prefixed = searchText(rows, "tea", { fields, prefix: true });
    const repeatedHit = results.find(({ row }) => row === rows[1]);
    const prefixedHit = prefixed.find(({ row }) => row === rows[1]);
    if (!repeatedHit || !prefixedHit) throw new Error("Expected an exact hit");
    expect(repeatedHit.score).toBeGreaterThan(prefixedHit.score);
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
  it("keeps marks in non-Latin token runs and splits each unspaced script", () => {
    expect(
      tokenize("α\u0301 ж\u0301 कि 中あカ กข ກຂ កខ ကခ").map(({ term }) => term),
    )
      .toEqual([
        "α",
        "ж",
        "कि",
        "中",
        "あ",
        "カ",
        "ก",
        "ข",
        "ກ",
        "ຂ",
        "ក",
        "ខ",
        "က",
        "ခ",
      ]);
  });

  it("orders kept marks canonically and retains the original offsets", () => {
    expect(tokenize("ש\u05c1\u05b8 ก\u0e49ข ๑๒")).toEqual([
      { term: "ש\u05b8\u05c1", start: 0, end: 3 },
      { term: "ก\u0e49", start: 4, end: 6 },
      { term: "ข", start: 6, end: 7 },
      { term: "๑๒", start: 8, end: 10 },
    ]);
    expect(tokenize("ᾳ")).toEqual([{ term: "αι", start: 0, end: 1 }]);
  });

  it("matches only vectors from the same embedding model and dimension", () => {
    const fixtureEmbed = createEmbedForTestingOnly(({ text }) => {
      switch (text) {
        case "ready":
          return { status: "ready", modelDigest: "model-a", values: [1, 0] };
        case "old model":
          return { status: "ready", modelDigest: "model-b", values: [1, 0] };
        case "old dimension":
          return { status: "ready", modelDigest: "model-a", values: [1, 0, 0] };
        case "pending":
          return { status: "pending" };
        case "error":
          return { status: "error", message: "Embedding failed" };
      }
    });
    const rows = ["old model", "old dimension", "pending", "error", "ready"];
    const key = (text: string) => fixtureEmbed({ sink: "model", text }).result;
    expect(nearest(rows, key, key("ready"))).toEqual([{
      row: "ready",
      distance: 0,
    }]);
    expect(fixtureEmbed({ sink: "model", text: "pending" })).toEqual({
      pending: true,
      result: undefined,
      error: undefined,
    });
    expect(fixtureEmbed({ sink: "model", text: "error" })).toEqual({
      pending: false,
      result: undefined,
      error: "Embedding failed",
    });
    expect(() => fixtureEmbed({ sink: "model", text: "missing" }))
      .toThrow("Missing embedding fixture");
    expect(() => embed({ sink: "model", text: "ready" }))
      .toThrow("Embedding requires a supplied response");
  });

  it("matches Math.log across searchLog boundary branches and sampled inputs", () => {
    expect(searchLog(1)).toBe(0);
    const samples = [
      1 + 2 ** -40,
      1 + 2 ** -20,
      1 + 2 ** -10,
      2 - 2 ** -52,
      2,
      2 + 2 ** -40,
      Math.SQRT2,
      1.38,
      1.42,
      1.5,
      Math.E,
      4,
      10,
      100,
      1000,
      1e6,
    ];
    for (const value of samples) {
      const actual = searchLog(value);
      const expected = Math.log(value);
      const tolerance = Math.max(1e-15, Math.abs(expected) * 1e-14);
      expect(Math.abs(actual - expected)).toBeLessThanOrEqual(tolerance);
    }
  });
});
