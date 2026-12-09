import { expect } from "@std/expect";

import { isWithinCodePointLimit } from "@/codec-common";
import { describe, it } from "@commonfabric/test-support/test";

describe("isWithinCodePointLimit()", () => {
  // A limit of four code points. Each string beside it is named for its length
  // in code points; the ones holding characters outside the Basic Multilingual
  // Plane and a lone surrogate are longer than that in UTF-16 code units, and
  // within twice the limit, so their code points are what is counted.

  const limit = 4;

  it("returns `true` for a string of at most the limit in code units", () => {
    for (const text of ["", "a", "abcd"]) {
      expect({ text, within: isWithinCodePointLimit(text, limit) })
        .toEqual({ text, within: true });
    }
  });

  it("returns `true` for a string within the limit in code points but past it in code units", () => {
    for (const text of ["\u{1F600}\u{1F600}\ud800k", "\u{1F600}\u{1F600}"]) {
      expect({ text, within: isWithinCodePointLimit(text, limit) })
        .toEqual({ text, within: true });
    }
  });

  it("returns `false` for a string past the limit in code points", () => {
    for (const text of ["abcde", "\u{1F600}\u{1F600}\ud800kk", "x".repeat(9)]) {
      expect({ text, within: isWithinCodePointLimit(text, limit) })
        .toEqual({ text, within: false });
    }
  });

  it("counts a lone surrogate as one code point", () => {
    expect(isWithinCodePointLimit("𐀀\ud800\ud800", 3)).toBe(true);
    expect(isWithinCodePointLimit("\udc00\ud800\ud800\ud800", 3)).toBe(false);
  });

  it("returns `true` for a string of any length given no limit", () => {
    expect(isWithinCodePointLimit("x".repeat(2 ** 16), Infinity)).toBe(true);
  });
});
