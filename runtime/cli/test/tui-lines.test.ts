/**
 * Line-offset helpers: where each line starts and which line an offset is on.
 */

import { expect } from "@std/expect";

import { computeLineStarts, lineIndexOf } from "../lib/tui/lines.ts";
import { describe, it } from "@commonfabric/test-support/test";

describe("lines", () => {
  describe("computeLineStarts() / lineIndexOf()", () => {
    it("maps every offset in multi-line text to its 0-based line index", () => {
      const text = "alpha\nbeta\n\ngamma";
      const starts = computeLineStarts(text);
      expect(starts).toEqual([0, 6, 11, 12]);
      expect(lineIndexOf(starts, 0)).toBe(0);
      expect(lineIndexOf(starts, 5)).toBe(0);
      expect(lineIndexOf(starts, 6)).toBe(1);
      expect(lineIndexOf(starts, 10)).toBe(1);
      expect(lineIndexOf(starts, 11)).toBe(2);
      expect(lineIndexOf(starts, 12)).toBe(3);
      expect(lineIndexOf(starts, text.length)).toBe(3);
    });

    it("handles empty and single-line text", () => {
      expect(computeLineStarts("")).toEqual([0]);
      expect(lineIndexOf([0], 0)).toBe(0);
      expect(computeLineStarts("solo")).toEqual([0]);
      expect(lineIndexOf([0], 2)).toBe(0);
    });
  });
});
