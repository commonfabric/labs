import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { onBoth } from "./knitting.ts";
import type { Slip } from "./schemas.ts";

function answered(answer: Slip["answer"]): Slip {
  return {
    round: 59,
    side: "right",
    by: "Callum",
    from: 4,
    to: 3,
    yarns: "bb",
    charted: "ww",
    answer,
    story: "",
    since: "",
  };
}

describe("onBoth()", () => {
  it("returns `false` until the other sleeve has the copied change", () => {
    expect(onBoth(answered("same"), 58)).toBe(false);
    expect(onBoth(answered("same"), 59)).toBe(true);
  });

  it("returns `false` for a change that the other sleeve does not copy", () => {
    expect(onBoth(answered("chart"), 60)).toBe(false);
    expect(onBoth(answered("passed"), 60)).toBe(false);
    expect(onBoth(answered("open"), 0)).toBe(false);
  });

  it("returns `true` for a change that belongs to the chart", () => {
    expect(onBoth(answered("family"), 0)).toBe(true);
  });
});
