import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { INK, inOval, pen } from "./pen.mts";

describe("pen", () => {
  for (const slope of [0.3, -0.3]) {
    it(`fills a shape from top to bottom with a slope of ${slope}`, () => {
      const p = pen(1);
      p.fill(
        inOval(100, 100, 60, 40),
        [40, 60, 160, 140],
        INK.black,
        4,
        1,
        slope,
      );
      const rows = p.dots.map(({ y }) => y);
      expect(rows.some((y) => y < 75)).toBe(true);
      expect(rows.some((y) => y > 125)).toBe(true);
    });
  }
});
