import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { compare, type Item, normalized, type Outcome } from "./report.ts";

/** Makes the outcome of a server with one item. */
function outcome(item?: Item, ...log: string[]): Outcome {
  return { items: new Map(item ? [["cake", item]] : []), log };
}

const nothing = { failures: [], notices: [], repairs: [] };

describe("report", () => {
  describe("compare()", () => {
    it("finds nothing where both servers do what is expected", () => {
      const good = outcome({ value: "2", expected: "2" });
      expect(compare(good, good)).toEqual(nothing);
    });

    it("fails for what only the previous server does", () => {
      const good = outcome({ value: "2", expected: "2" });
      const bad = outcome({ value: "0", expected: "2" });
      expect(compare(good, bad)).toEqual({
        ...nothing,
        failures: ["cake: expected 2, got 0"],
      });
    });

    it("notes what neither server does", () => {
      const lost = outcome({ value: "0", expected: "2" });
      const partly = outcome({ value: "1", expected: "2" });
      expect(compare(lost, partly)).toEqual({
        ...nothing,
        notices: ["cake: expected 2, got 1. The previous server gives 0"],
      });
    });

    it("names what only the checked server does", () => {
      const good = outcome({ value: "2", expected: "2" });
      const bad = outcome({ value: "0", expected: "2" });
      expect(compare(bad, good)).toEqual({
        ...nothing,
        repairs: ["cake: was 0"],
      });
    });

    it("compares both values where none is expected", () => {
      const result = compare(outcome({ value: "a" }), outcome({ value: "b" }));
      expect(result.failures).toEqual(["cake: expected a, got b"]);
    });

    it("fails for an item that the checked server did not come to", () => {
      const result = compare(outcome({ value: "a" }), outcome());
      expect(result.failures).toHaveLength(1);
    });

    it("fails once for each new kind of log line", () => {
      const before = outcome(undefined, "Parked space#0123456789ab after 3 s");
      const after = outcome(
        undefined,
        "Parked space#ba9876543210 after 12 s",
        "Lost the cake in space#0123456789ab",
        "Lost the cake in space#ba9876543210",
        "Rule did not run for one principal in space#0123456789ab",
      );
      expect(compare(before, after).failures).toEqual([
        "The server logs what the previous one does not: " +
        "Lost the cake in space#0123456789ab",
      ]);
    });
  });

  describe("normalized()", () => {
    it("removes identifiers and numbers and keeps the words", () => {
      const line = "Refused did:peer:3zAb9 plan 0123456789abcdef at 17";
      expect(normalized(line)).toBe("Refused did plan id at 0");
    });
  });
});
