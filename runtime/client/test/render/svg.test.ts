import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import vectors from "../../../core/verify/vectors/svg.json" with {
  type: "json",
};
import type { DomElement } from "../../src/render/dom.ts";
import { writeGeometry } from "../../src/render/svg.ts";

/** Returns what the element holds after a write, or `undefined` if refused. */
function written(name: string, value: unknown) {
  const attributes = new Map<string, string>();
  const element = {
    setAttribute: (key: string, text: string) => attributes.set(key, text),
  } as unknown as DomElement;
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
});
