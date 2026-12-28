import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { drawThree } from "./lots.ts";

/** The middle of each of `count` equal parts of `[0, 1)`. */
function middles(count: number): number[] {
  return Array.from({ length: count }, (_, i) => (i + 0.5) / count);
}

/** Counts how often each ordered jury comes out of equally likely draws. */
function juries(count: number): Map<string, number> {
  const seen = new Map<string, number>();
  for (const one of middles(count)) {
    for (const two of middles(count - 1)) {
      for (const three of middles(count - 2)) {
        const { first, second, third } = drawThree(one, two, three, count);
        const jury = `${first} ${second} ${third}`;
        seen.set(jury, (seen.get(jury) ?? 0) + 1);
      }
    }
  }
  return seen;
}

describe("drawThree", () => {
  for (const count of [3, 4, 5, 9]) {
    it(`gives each jury out of ${count} people the same chance`, () => {
      const seen = juries(count);
      expect(seen.size).toBe(count * (count - 1) * (count - 2));
      expect(new Set(seen.values())).toEqual(new Set([1]));
    });
  }

  it("never draws one person twice, or somebody who is not there", () => {
    const edges = [0, 0.2, 1 / 3, 0.5, 2 / 3, 0.999999999];
    for (const count of [3, 4, 7]) {
      for (const one of edges) {
        for (const two of edges) {
          for (const three of edges) {
            const drawn = Object.values(drawThree(one, two, three, count));
            expect(new Set(drawn).size).toBe(3);
            expect(drawn.every((n) => n >= 0 && n < count)).toBe(true);
          }
        }
      }
    }
  });
});
