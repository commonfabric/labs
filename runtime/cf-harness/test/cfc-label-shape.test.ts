import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";
import {
  CFC_ATOM_MAX_DEPTH,
  parseCfcAtom,
  parseCfcClause,
  parseCfcList,
} from "../src/cfc-label-shape.ts";

const nested = (depth: number): unknown => {
  let value: unknown = "leaf";
  for (let i = 0; i < depth; i++) value = { inner: value };
  return { type: "https://cfc.test/atom/deep", value };
};

describe("cfc-label-shape", () => {
  it("rebuilds an atom, a clause and a list, sharing nothing with the input", () => {
    const atom = { type: "https://cfc.test/atom/owner", subject: ["a"] };
    const parsed = parseCfcAtom(atom);
    expect(parsed).toEqual(atom);
    expect(parsed).not.toBe(atom);
    expect(parseCfcClause({ anyOf: ["public", atom] })).toEqual({
      anyOf: ["public", atom],
    });
    expect(parseCfcList(["public", atom], parseCfcClause)).toEqual([
      "public",
      atom,
    ]);
  });

  it("refuses what is not an atom or clause, and a list holding one", () => {
    expect(parseCfcAtom(3)).toBeUndefined();
    expect(parseCfcAtom({ anyOf: ["public"] })).toBeUndefined();
    expect(parseCfcAtom({ type: "x", value: Number.NaN })).toBeUndefined();
    expect(parseCfcClause({ anyOf: [] })).toBeUndefined();
    expect(parseCfcClause({ anyOf: ["a"], more: 1 })).toBeUndefined();
    expect(parseCfcList(["public", 3], parseCfcClause)).toBeUndefined();
    expect(parseCfcList("public", parseCfcClause)).toBeUndefined();
  });

  it("refuses an atom nested past the bound and admits one at it", () => {
    expect(parseCfcAtom(nested(CFC_ATOM_MAX_DEPTH - 1))).toBeDefined();
    expect(parseCfcAtom(nested(CFC_ATOM_MAX_DEPTH + 1))).toBeUndefined();
    const cycle: Record<string, unknown> = { type: "https://cfc.test/c" };
    cycle.self = cycle;
    expect(parseCfcAtom(cycle)).toBeUndefined();
  });
});
