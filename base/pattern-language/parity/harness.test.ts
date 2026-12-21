import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import { type ParityMap, runParity, validateParityMap } from "./harness.ts";
import { suites } from "./test/suites.ts";

describe("harness", () => {
  for (const [path, { decisions }] of suites) {
    it("names each original and counterpart once in " + path, () => {
      const originals = new Set<string>();
      const counterparts = new Set<string>();
      for (const entry of decisions) {
        expect(entry.originalTest.trim()).not.toBe("");
        expect(originals.has(entry.originalTest), entry.originalTest).toBe(
          false,
        );
        originals.add(entry.originalTest);
        if (entry.status === "dropped") {
          expect(entry.reason.trim(), entry.originalTest).not.toBe("");
        } else {
          expect(entry.counterpart.trim(), entry.originalTest).not.toBe("");
          expect(counterparts.has(entry.counterpart), entry.counterpart).toBe(
            false,
          );
          counterparts.add(entry.counterpart);
        }
      }
      expect(counterparts.size).toBeGreaterThan(0);
    });
  }

  const cases = ["original"];
  const map: ParityMap = [{
    originalTest: "original",
    status: "covered",
    counterpart: "trace",
  }];
  it("rejects an unmapped original, a stale entry and duplicate decisions", () => {
    const passes = new Map([[
      "trace",
      new Set(["plain", "rendered"] as const),
    ]]);
    expect(() => validateParityMap(cases, [], passes)).toThrow("Unmapped");
    expect(() => validateParityMap(["renamed"], map, passes)).toThrow(
      "Unknown",
    );
    expect(() => validateParityMap(cases, [...map, ...map], passes)).toThrow(
      "duplicate",
    );
  });
  it("requires a reason for a dropped behavior", () => {
    expect(() =>
      validateParityMap(cases, [{
        originalTest: "original",
        status: "dropped",
        reason: " ",
      }], new Map())
    ).toThrow("reason");
  });
  it("requires both routes to have passed for the named counterpart", async () => {
    for (const routes of [[], ["plain"], ["rendered"]] as const) {
      expect(() =>
        validateParityMap(
          cases,
          map,
          new Map([["trace", new Set<"plain" | "rendered">(routes)]]),
        )
      ).toThrow("Missing passing");
    }
    await expect(runParity(cases, map, new Map())).rejects.toThrow(
      "Missing passing",
    );
    const ran: string[] = [];
    await expect(runParity(
      cases,
      map,
      new Map([["trace", {
        plain() {
          ran.push("plain");
        },
        rendered() {
          ran.push("rendered");
          throw new Error("rejected");
        },
      }]]),
    )).rejects.toThrow("failed in rendered");
    expect(ran).toEqual(["plain", "rendered"]);
  });

  it("accepts a reasoned exclusion and a trace that passes both routes", async () => {
    const ran: string[] = [];
    await runParity(
      [...cases, "excluded"],
      [...map, {
        originalTest: "excluded",
        status: "dropped",
        reason: "No field to submit.",
      }],
      new Map([["trace", {
        plain() {
          ran.push("plain");
        },
        rendered() {
          ran.push("rendered");
        },
      }]]),
    );
    expect(ran).toEqual(["plain", "rendered"]);
  });

  it("rejects an empty or repeated original inventory", () => {
    for (const originals of [[], ["original", "original"]]) {
      expect(() => validateParityMap(originals, map, new Map())).toThrow(
        "unique original tests",
      );
    }
  });
});
