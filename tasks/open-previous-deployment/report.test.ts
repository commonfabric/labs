import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  compare,
  diagnosis,
  type Item,
  normalized,
  type Outcome,
  table,
} from "./report.ts";

/** Makes the outcome of a server with one item. */
function outcome(item?: Item, ...log: string[]): Outcome {
  return {
    items: new Map(item ? [["cake", item]] : []),
    log: log.map((text) => ({ at: 0, text })),
  };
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

    it("fails for an item that the checked server did not come to", () => {
      const result = compare(
        outcome({ value: "a", expected: "a" }),
        outcome(),
      );
      expect(result.failures).toHaveLength(1);
      const lost = outcome({ value: "a", expected: "b" });
      expect(compare(lost, outcome())).toEqual({
        ...nothing,
        notices: ["cake: the checked server did not come to this"],
      });
    });

    it("expects a waiting sink only across a successful change to services", () => {
      const old = outcome(
        undefined,
        'This release does not read the field "services" of the configuration.',
      );
      const line =
        "Stored requests wait for a service that this server no longer has";
      const { log } = outcome(
        undefined,
        'The field "sinks" of the configuration only identifies stored answers.',
        line,
      );
      const items = new Map([
        ["a request without an answer gets one", {
          value: "false",
          expected: "false",
        }],
        ["answered requests are not sent again", {
          value: "[0,0,0]",
          expected: "[0,0,0]",
        }],
      ]);
      const warning = "The server logs what the previous one does not: " + line;
      expect(compare(old, { items, log })).toEqual(nothing);
      expect(compare(outcome(), { items, log }).failures).toContain(warning);
      items.get("answered requests are not sent again")!.value = "[1,1,1]";
      const result = compare(old, { items, log });
      expect(result.failures).toHaveLength(2);
      expect(result.failures).toContain(warning);
    });

    it("fails once for each new kind of log line", () => {
      const before = outcome(undefined, "Parked space#0123456789ab after 3 s");
      const after = outcome(
        undefined,
        "Parked space#ba9876543210 after 12 s",
        "Lost the cake in space#0123456789ab",
        "Lost the cake in space#ba9876543210",
        "Rule did not run for one principal in space#0123456789ab",
        "Plan 0123456789ab: replaced by ba9876543210",
        "Plan 0123456789ab: stays as it is: This compiler gives the same plan",
        "Plan 0123456789ab: stays as it is: The source is too large to compile",
      );
      expect(compare(before, after).failures).toEqual([
        "The server logs what the previous one does not: " +
        "Lost the cake in space#0123456789ab",
        "The server logs what the previous one does not: " +
        "Plan 0123456789ab: stays as it is: The source is too large to compile",
      ]);
    });
  });

  describe("table()", () => {
    it("shows what each server did in cells that stay whole", () => {
      const good = outcome({ value: "2", expected: "2" });
      const bad = outcome({ value: "a|b\n<c>", expected: "2" });
      expect(table(good, bad, new Map()).at(-1)).toBe(
        "| cake | as expected | a\\|b &lt;c> |",
      );
      expect(table(good, outcome(), good.items).slice(2)).toEqual([
        "| cake | as expected | not tried |",
        "| cake | as expected | |",
      ]);
    });
  });

  describe("diagnosis()", () => {
    it("has the queue of a failed item and the last lines of a log", () => {
      const failed = { value: "0", expected: "2", state: ["rule_queue: 7"] };
      const log = Array.from({ length: 201 }, (_, i) => ({
        at: Date.UTC(2026, 0, 1, 3, 4, 5, i),
        text: `line ${i}`,
      }));
      const text = diagnosis(
        new Map([["New", outcome(failed).items]]),
        new Map([["New", log]]),
      ).join("\n");
      expect(text).toContain('New: the queue when "cake" failed');
      expect(text).toContain("rule_queue: 7");
      expect(text).toContain("03:04:05.200 line 200");
      expect(text).toContain("03:04:05.001 line 1\n");
      expect(text).not.toContain("line 0\n");
    });
  });

  describe("normalized()", () => {
    it("removes identifiers and numbers and keeps the words", () => {
      const line = "Refused did:peer:3zAb9 plan 0123456789abcdef at 17";
      expect(normalized(line)).toBe("Refused did plan id at 0");
    });
  });
});
