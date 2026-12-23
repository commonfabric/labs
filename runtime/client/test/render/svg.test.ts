import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import vectors from "../../../core/verify/vectors/svg.json" with {
  type: "json",
};
import type { DomElement } from "../../src/render/dom.ts";
import {
  refusedGeometry,
  updateGeometry,
  writeGeometry,
} from "../../src/render/svg.ts";

/** An element that only stores `attributes`. */
function stub(attributes: Map<string, string>) {
  return {
    setAttribute: (key: string, text: string) => attributes.set(key, text),
    removeAttribute: (key: string) => attributes.delete(key),
  } as unknown as DomElement;
}

/** Returns what the element holds after a write, or `undefined` if refused. */
function written(name: string, value: unknown) {
  const attributes = new Map<string, string>();
  const element = stub(attributes);
  const accepted = writeGeometry(element, name, value);
  expect(attributes.size).toBe(accepted ? 1 : 0);
  return attributes.get(name);
}

describe("svg", () => {
  describe("writeGeometry()", () => {
    // The plan verifier's test reads the same list.
    for (const [name, { accepted, refused }] of Object.entries(vectors)) {
      it(`writes the values of \`${name}\` that the verifier accepts`, () => {
        for (const value of accepted) expect(written(name, value)).toBe(value);
        for (const value of refused) {
          expect([value, written(name, value)]).toEqual([value, undefined]);
        }
      });
    }

    it("writes a boolean only to `aria-hidden`", () => {
      expect(written("aria-hidden", true)).toBe("true");
      expect(written("aria-label", true)).toBeUndefined();
      expect(written("fill", true)).toBeUndefined();
    });

    it("refuses a name with half of a character", () => {
      expect(written("aria-label", "\uD83C\uDF15")).toBe("\uD83C\uDF15");
      expect(written("aria-label", "\uD83C")).toBeUndefined();
    });

    it("refuses a number, which the compiler writes as text", () => {
      expect(written("cx", 6)).toBeUndefined();
    });
  });

  describe("updateGeometry()", () => {
    /** Returns the attribute after `value` replaces `before`. */
    function updated(name: string, before: string, value: unknown) {
      const attributes = new Map([[name, before]]);
      const accepted = updateGeometry(stub(attributes), name, value);
      return [accepted, attributes.get(name)];
    }

    for (const [name, { accepted, refused }] of Object.entries(vectors)) {
      it(`accepts the same values of \`${name}\` as for a literal`, () => {
        for (const value of accepted) {
          expect(updated(name, "old", value)).toEqual([true, value]);
        }
        for (const value of refused) {
          expect([value, ...updated(name, "old", value)])
            .toEqual([value, false, undefined]);
        }
      });
    }

    it("writes a finite number", () => {
      expect(updated("cx", "1", -2.5)).toEqual([true, "-2.5"]);
      expect(updated("cx", "1", 1e21)).toEqual([true, "1e+21"]);
      expect(updated("cx", "1", 3n)).toEqual([true, "3"]);
      expect(updated("cx", "1", NaN)).toEqual([false, undefined]);
      expect(updated("cx", "1", Infinity)).toEqual([false, undefined]);
    });

    it("removes the attribute for an absent value", () => {
      expect(updated("fill", "red", undefined)).toEqual([true, undefined]);
    });

    it("limits the length of a path and of a list of points", () => {
      const path = (length: number) => "M".padEnd(length, "0");
      expect(updated("d", "M", path(16_384))[0]).toBe(true);
      expect(updated("d", "M", path(16_385))).toEqual([false, undefined]);
      expect(updated("points", "0 0", "0 0".padEnd(16_385))[0]).toBe(false);
      expect(updated("aria-label", "", path(16_385))[0]).toBe(true);
    });
  });

  describe("refusedGeometry()", () => {
    it("returns the attribute without its value", () => {
      expect(refusedGeometry("fill", "url(#x)")).toBe("fill");
      expect(refusedGeometry("d", "M0 0x")).toBe("d");
    });

    it("returns the limit for a path that is too long", () => {
      expect(refusedGeometry("d", "M".padEnd(16_385, "0")))
        .toBe("d (more than 16384 characters)");
    });
  });
});
