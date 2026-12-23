import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { highlights, profileNames } from "../../src/bindings/surface.ts";

describe("surface", () => {
  describe("highlights()", () => {
    it("returns the same spans for named fields and for numbered columns", () => {
      const spans = [
        { from: 0, to: 4, active: false },
        { from: 4, to: 9, active: true },
      ];
      expect(highlights([
        { active: false, range: { from: 0, to: 4 } },
        { active: true, range: { from: 4, to: 9 } },
      ])).toEqual(spans);
      expect(highlights([
        { 0: false, 1: { 0: 0, 1: 4 } },
        { 0: true, 1: { 0: 4, 1: 9 } },
      ])).toEqual(spans);
    });

    it("throws for a span that ends before it starts", () => {
      expect(() => highlights([{ active: true, range: { from: 4, to: 0 } }]))
        .toThrow(TypeError);
    });
  });

  describe("profileNames()", () => {
    it("returns the same names for named fields and for numbered columns", () => {
      const names = new Map([["did:key:a", "Ada"], ["did:key:b", "Bo"]]);
      expect(profileNames([
        { displayName: "Ada", principal: "did:key:a" },
        { displayName: "Bo", principal: "did:key:b" },
      ])).toEqual(names);
      expect(profileNames([
        { 0: "Ada", 1: "did:key:a" },
        { 0: "Bo", 1: "did:key:b" },
      ])).toEqual(names);
    });

    it("skips a row without a name or a principal", () => {
      expect(profileNames([
        undefined,
        { principal: "did:key:a" },
        { displayName: "Bo" },
      ])).toEqual(new Map());
      expect(profileNames(undefined)).toEqual(new Map());
    });
  });
});
