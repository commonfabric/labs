import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { bursts, burstTexts, ranking } from "./bench-writers.ts";

describe("bench-writers", () => {
  describe("ranking()", () => {
    it("counts one vote of each person for every option", () => {
      const lines = ranking("yellow");
      expect(lines).toHaveLength(bursts.options);
      expect(lines[0]).toBe("Place 1: 0 green, 10 yellow, 0 red");
    });

    it("has no line in common between two bursts that follow each other", () => {
      const yellow = new Set(ranking("yellow"));
      expect(ranking("green").filter((line) => yellow.has(line))).toEqual([]);
    });
  });

  describe("burstTexts()", () => {
    it("returns eight texts, none of which is part of another burst's", () => {
      const texts = [1, 11, 111].flatMap(burstTexts);
      expect(burstTexts(1)).toHaveLength(8);
      // The watching page has them all once it shows each text somewhere.
      for (const text of texts) {
        expect(texts.filter((other) => other.includes(text))).toEqual([text]);
      }
    });
  });
});
