import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import type { ValueShape } from "../../src/render/ir.ts";
import { restoreNames } from "../../src/render/names.ts";

/** Describes one part of a value. */
function shape(kind: string, fields: ValueShape[] = [], name = ""): ValueShape {
  return { kind, name, fields };
}

describe("names", () => {
  describe("restoreNames()", () => {
    it("returns a record's columns under their field names", () => {
      const record = shape("record", [
        shape("string", [], "text/plain"),
        shape("record", [shape("number", [], "size")], "font"),
      ]);
      expect(restoreNames(record, { 0: "a", 1: { 0: 12 } })).toEqual({
        "text/plain": "a",
        font: { size: 12 },
      });
    });

    it("defines a field named like an accessor of `Object.prototype`", () => {
      const record = shape("record", [shape("string", [], "__proto__")]);
      const named = restoreNames(record, { 0: "x" });
      expect(Object.entries(named as object)).toEqual([["__proto__", "x"]]);
      expect(Object.getPrototypeOf(named)).toBe(Object.prototype);
    });

    it("returns the name of the current enum case, inside a list too", () => {
      const literal = shape("literal", [
        shape("string", [], "auto"),
        shape("string", [], "dark"),
      ]);
      expect(restoreNames(shape("array", [literal]), [1, 0])).toEqual([
        "dark",
        "auto",
      ]);
    });

    it("returns the current case of a union without its tag", () => {
      const union = shape("union", [
        shape("number"),
        shape("record", [shape("string", [], "light")]),
      ]);
      expect(restoreNames(union, { tag: 0, payload: 4 })).toBe(4);
      expect(restoreNames(union, { tag: 1, payload: { 0: "red" } })).toEqual({
        light: "red",
      });
    });

    it("returns an absent value and a part without names as they are", () => {
      const record = shape("record", [shape("string", [], "name")]);
      expect(restoreNames(shape("optional", [record]), undefined))
        .toBeUndefined();
      const tagged = { tag: 0, payload: "did:key:z" };
      expect(restoreNames(shape("value"), tagged)).toBe(tagged);
    });

    it("leaves out an absent optional field and keeps a present `undefined`", () => {
      const record = shape("record", [
        shape("optional", [shape("string")], "accent"),
        shape("optional", [shape("string")], "border"),
        shape("string", [], "text"),
      ]);
      const named = restoreNames(record, { 1: undefined, 2: "a" });
      expect(Object.entries(named as object)).toEqual([
        ["border", undefined],
        ["text", "a"],
      ]);
    });

    it("throws for a record without a required field", () => {
      const record = shape("record", [shape("string", [], "text")]);
      expect(() => restoreNames(record, {})).toThrow(TypeError);
    });

    it("throws for a value of another kind", () => {
      expect(() => restoreNames(shape("record"), "red")).toThrow(TypeError);
      expect(() => restoreNames(shape("array", [shape("string")]), {}))
        .toThrow(TypeError);
      expect(() => restoreNames(shape("union"), { tag: 0 })).toThrow(TypeError);
      const literal = shape("literal", [shape("string", [], "auto")]);
      for (const value of [1, -1, 0.5, "auto", true, {}]) {
        expect(() => restoreNames(literal, value)).toThrow(TypeError);
      }
    });
  });
});
