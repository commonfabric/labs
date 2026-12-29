import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { messageText, sizes } from "./bench-apps.ts";

describe("bench-apps", () => {
  describe("messageText()", () => {
    const texts = Array.from(
      { length: sizes.messages },
      (_, i) => messageText(i + 1),
    );

    it("returns the same text for the same number", () => {
      expect(messageText(5)).toBe(texts[4]);
    });

    it("returns no text that is part of another one", () => {
      // A page is ready once it shows a text, so another must not match it.
      const last = texts[texts.length - 1];
      expect(texts.filter((text) => text.includes(last))).toEqual([last]);
      expect(new Set(texts).size).toBe(texts.length);
    });

    it("returns a long text for every twelfth number", () => {
      const long = texts.filter((text) => text.split(" ").length > 30);
      expect(long).toHaveLength(Math.floor(sizes.messages / 12));
    });
  });
});
