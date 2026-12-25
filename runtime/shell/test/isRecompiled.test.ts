import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { isRecompiled } from "../src/row/space-act.ts";

const [released, compiled, again, saved] = ["a1", "b2", "c3", "d4"]
  .map((byte) => byte.repeat(32));

/** One replacement as view 8 gives it. */
function link(from: string, to: string, kind: "other" | "bundle" | "server") {
  return from + to + { other: "00", bundle: "01", server: "02" }[kind];
}

describe("isRecompiled()", () => {
  const first = link(released, compiled, "server");

  it("accepts what the server compiled from the source of the plan", () => {
    expect(isRecompiled(first, released)).toBe(true);
    const later = first + link(compiled, again, "server");
    expect(isRecompiled(later, released)).toBe(true);
    const earlier = link(saved, released, "other") + first;
    expect(isRecompiled(earlier, released)).toBe(true);
  });

  it("refuses a plan that somebody else installed", () => {
    for (const kind of ["other", "bundle"] as const) {
      const direct = link(released, saved, kind);
      expect(isRecompiled(direct, released)).toBe(false);
      expect(isRecompiled(first + link(compiled, saved, kind), released))
        .toBe(false);
      expect(isRecompiled(direct + link(saved, again, "server"), released))
        .toBe(false);
    }
  });

  it("refuses a history without the plan", () => {
    expect(isRecompiled("", released)).toBe(false);
    expect(isRecompiled(link(compiled, again, "server"), released)).toBe(false);
  });
});
