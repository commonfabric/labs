import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { sameSource } from "../src/row/space-act.ts";

const [released, compiled, again, saved] = ["a1", "b2", "c3", "d4"]
  .map((byte) => byte.repeat(32));

/** One replacement as view 8 gives it. */
function link(from: string, to: string, same: boolean) {
  return from + to + (same ? "01" : "00");
}

describe("sameSource()", () => {
  it("accepts what the server compiled from the source of the plan", () => {
    const first = link(released, compiled, true);
    expect(sameSource(first, released)).toBe(true);
    expect(sameSource(first + link(compiled, again, true), released))
      .toBe(true);
    expect(sameSource(link(saved, released, false) + first, released))
      .toBe(true);
  });

  it("refuses a plan with another source", () => {
    const first = link(released, compiled, true);
    expect(sameSource(link(released, saved, false), released)).toBe(false);
    expect(sameSource(first + link(compiled, saved, false), released))
      .toBe(false);
    const later = link(released, saved, false) + link(saved, again, true);
    expect(sameSource(later, released)).toBe(false);
  });

  it("refuses a history without the plan", () => {
    expect(sameSource("", released)).toBe(false);
    expect(sameSource(link(compiled, again, true), released)).toBe(false);
  });
});
