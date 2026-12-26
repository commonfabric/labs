import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { clues, plain, score } from "./match.ts";

/** How many clues of a question a note has. */
function hits(question: string, note: string): number {
  return score(plain(note), clues(question).join(" "));
}

describe("match", () => {
  it("finds a word of the question in a note", () => {
    for (
      const word
        of "care cares cared carer caring bake baker bakers sewed sewing skier bees ice gas van repairs repaired accordion"
          .split(" ")
    ) {
      expect({ word, found: hits(word, `Ivo: ${word}`) > 0 })
        .toEqual({ word, found: true });
    }
  });

  it("finds a word with another ending", () => {
    expect(hits("bake", "loves baking")).toBeGreaterThan(0);
    expect(hits("sewed", "can sew")).toBeGreaterThan(0);
    expect(hits("skier", "teaches skiing")).toBeGreaterThan(0);
    expect(hits("repairs", "repaired his own")).toBeGreaterThan(0);
  });

  it("does not find a short word at the start of a longer one", () => {
    expect(hits("car", "takes care of her mother")).toBe(0);
    expect(hits("van", "sells vanilla")).toBe(0);
  });

  it("leaves out words that say nothing about who could help", () => {
    expect(clues("who still has the time to help")).toEqual([]);
  });
});
