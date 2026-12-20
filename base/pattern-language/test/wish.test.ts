import { expect } from "@std/expect";
import {
  isReady,
  isUnavailable,
  type PatternState,
  type Wish,
} from "@commonfabric/pattern-language";
import { describe, it } from "@commonfabric/test-support/test";

describe("T-LANG-23 wish bindings", () => {
  it("reads a supplied value and distinguishes an empty offer from refusal", () => {
    type Input = { taster?: Wish<{ name: string }, "home", "taster"> };
    const read = (s: PatternState<Input>) => s.taster?.name;
    expect(read({ taster: { name: "Alex" } })).toBe("Alex");
    expect(isReady(read({}))).toBe(true);
    expect(isUnavailable(read({}))).toBe(false);
  });
});
