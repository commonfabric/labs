import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import type { Replacement } from "../protocol/collaborative.ts";
import { apply, batch, splice } from "./edit.ts";

describe("editor input batches", () => {
  it("uses the caret to locate replacements inside repeated text", () => {
    expect(splice("aaa", "aaaa", 2)).toEqual({ from: 1, to: 1, insert: "a" });
    expect(splice("aaaa", "aaa", 1)).toEqual({ from: 1, to: 2, insert: "" });
  });
  it("keeps intervening words out of a batch of disjoint local edits", () => {
    const first = { from: 0, to: 0, insert: "Bring " };
    const second = { from: 11, to: 11, insert: "!" };
    const grouped = batch([first], second);
    expect(grouped).toEqual([first, { from: 5, to: 5, insert: "!" }]);
    expect(apply("bread", grouped)).toBe("Bring bread!");
  });
  it("preserves sequential text for generated overlapping insertions, deletions and replacements", () => {
    let seed = 417;
    const draw = (length: number) =>
      ((seed = Math.imul(1664525, seed) + 1013904223 >>> 0) >>> 7) % length;
    for (let i = 0; i < 100; i++) {
      const base = "abc🎵".repeat(draw(8));
      let text = base;
      let edits: Replacement[] = [];
      for (let j = 0; j < 40; j++) {
        const from = draw(text.length + 1);
        const to = from + draw(text.length - from + 1);
        const insert = ["", "abc", "🎵", "x"][draw(4)];
        const next = text.slice(0, from) + insert + text.slice(to);
        edits = batch(edits, splice(text, next, from + insert.length));
        expect(apply(base, edits)).toBe(next);
        text = next;
      }
    }
  });
});
