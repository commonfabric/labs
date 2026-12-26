import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  between,
  type Dot,
  dropCovered,
  PAPER,
  readPicture,
  writeLayers,
  writePicture,
} from "./crayon.mts";

/** A line of dots across the paper, in one color. */
function line(count: number, ink: string): Dot[] {
  return Array.from({ length: count }, (_, i) => ({
    x: 2 + i % (PAPER - 4),
    y: 2 + Math.floor(i / (PAPER - 4)),
    ink,
    spread: 0.5,
  }));
}

describe("crayon", () => {
  it("reads back what it wrote, oldest dot first", () => {
    const dots = [
      ...line(5, "#333"),
      { x: 90, y: 40, ink: "#d43", spread: 0 },
      ...line(3, "#27c"),
    ];
    expect(readPicture(writePicture(dots))).toEqual(dots);
  });

  it("reads an empty paper as no dots", () => {
    expect(readPicture("")).toEqual([]);
    expect(writePicture([])).toBe("");
  });

  it("keeps each layer within the length of one style value", () => {
    const dots = line(2000, "#3a4");
    const layers = writeLayers(dots);
    expect(layers.length).toBeGreaterThan(1);
    for (const layer of layers) expect(layer.length).toBeLessThanOrEqual(4096);
    expect(readPicture(layers.join("|"))).toEqual(dots);
  });

  it("drops a dot under a later one of its size, and no other", () => {
    const under = { x: 50, y: 50, ink: "#333", spread: 0.5 };
    const beside = { x: 80, y: 50, ink: "#333", spread: 0.5 };
    const over = { x: 50, y: 50, ink: "#d43", spread: 0.5 };
    expect(dropCovered([under, beside, over])).toEqual([beside, over]);
    expect(dropCovered([over, { ...under, spread: 0 }])).toHaveLength(2);
  });

  it("fills a line between two points and stays on the paper", () => {
    const from = { x: 190, y: 100, ink: "#333", spread: 1 };
    const dots = between(from, 230, 100);
    expect(dots.length).toBeGreaterThan(5);
    for (const { x, y, ink } of dots) {
      expect(x).toBeLessThanOrEqual(PAPER - 2);
      expect(Math.abs(y - 100)).toBeLessThanOrEqual(3);
      expect(ink).toBe("#333");
    }
  });
});
