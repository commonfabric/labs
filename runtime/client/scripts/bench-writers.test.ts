import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  bursts,
  burstTexts,
  deliveries,
  dueTimes,
  ranking,
  steady,
} from "./bench-writers.ts";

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

  describe("dueTimes()", () => {
    it("spreads the edits evenly over the load", () => {
      const times = dueTimes(2);
      expect(times).toHaveLength(2 * steady.editsPerSecond);
      expect(times[0]).toBe(0);
      expect(times[steady.editsPerSecond]).toBe(1000);
    });
  });

  describe("deliveries()", () => {
    it("returns the time from each edit to its change", () => {
      const changes = [{ ms: 13, bytes: 5 }, { ms: 27, bytes: 6 }];
      expect(deliveries([10, 20], changes))
        .toEqual([{ ms: 3, bytes: 5 }, { ms: 7, bytes: 6 }]);
    });

    it("throws when a change is missing", () => {
      expect(() => deliveries([10, 20], [{ ms: 13, bytes: 5 }]))
        .toThrow("1 changes for 2 edits");
    });
  });
});
