import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";
import type { CoverageExclusion } from "./policy.ts";
import * as policy from "./policy.ts";
import { TEST_DIALS } from "./testing.ts";

/**
 * Members a repository leaves out of the coverage gate, for the table's row.
 */
const EXCLUDED: ReadonlyMap<string, CoverageExclusion> = new Map([
  ["runtime/memory", { kind: "size", reason: "too big" }],
  ["base/static", { kind: "source", reason: "measured elsewhere" }],
]);

// A dial nobody documented is a number that decides what runs and cannot
// be found, so the two halves of this module are held to each other.
const TABLE = policy.dialTable(TEST_DIALS, EXCLUDED);
const NAMED_IN_TABLE = new Set<string>(TABLE.map((dial) => dial.name));

/** Every dial, and the two rows the table names beside them. */
const DIAL_NAMES = [
  ...Object.keys(TEST_DIALS),
  "FULL_RUN_LABEL",
  "EXCLUDED_FROM_COVERAGE_GATE",
];

/** The dials the table says are computed rather than chosen. */
const DERIVED = new Set<string>(
  TABLE.filter((dial) => dial.setBy === "derived").map((dial) => dial.name),
);

/** The shares that have to sum to one, each group on its own. */
const SUMMED = [
  ["FILL_VALUE_SHARE", "FILL_DENSITY_SHARE", "FILL_EXPLORATION_SHARE"],
  ["VALUE_FLOOR", "WEIGHT_PROVEN", "WEIGHT_BREADTH", "WEIGHT_CHURN"],
] as const;

/**
 * One way to break each relation `deriveDials()` holds the dials to: the
 * dials moved, and every dial the refusal has to name.
 */
const BREAKS: ReadonlyArray<{
  moved: Partial<policy.ChosenDials>;
  names: readonly string[];
}> = [
  {
    moved: { FILL_VALUE_SHARE: TEST_DIALS.FILL_VALUE_SHARE + 0.1 },
    names: SUMMED[0],
  },
  {
    moved: { WEIGHT_CHURN: TEST_DIALS.WEIGHT_CHURN + 0.1 },
    names: SUMMED[1],
  },
  {
    moved: {
      LANE_BOUND_SECONDS: TEST_DIALS.LANE_PROLOGUE_SECONDS +
        TEST_DIALS.LANE_SAFETY_SECONDS,
    },
    names: [
      "LANE_BUDGET_SECONDS",
      "LANE_BOUND_SECONDS",
      "LANE_PROLOGUE_SECONDS",
      "LANE_SAFETY_SECONDS",
    ],
  },
  {
    moved: { FULL_LANE_BOUND_SECONDS: TEST_DIALS.LANE_PROLOGUE_SECONDS },
    names: [
      "FULL_LANE_BUDGET_SECONDS",
      "FULL_LANE_BOUND_SECONDS",
      "LANE_PROLOGUE_SECONDS",
      "LANE_SAFETY_SECONDS",
    ],
  },
  { moved: { UNMEASURED_COST_SECONDS: 0 }, names: ["UNMEASURED_COST_SECONDS"] },
  { moved: { FLAKE_MIN_EXECUTIONS: 1 }, names: ["FLAKE_MIN_EXECUTIONS"] },
  {
    moved: { FLAKE_ANCHOR_EXECUTIONS: TEST_DIALS.FLAKE_MIN_EXECUTIONS },
    names: ["FLAKE_ANCHOR_EXECUTIONS", "FLAKE_MIN_EXECUTIONS"],
  },
  {
    moved: { MAX_EXECUTIONS: TEST_DIALS.FLAKE_ANCHOR_EXECUTIONS - 1 },
    names: ["MAX_EXECUTIONS", "FLAKE_ANCHOR_EXECUTIONS"],
  },
  {
    moved: { FLAKE_ANCHOR_RATE: 0, FLAKE_EXCLUSION_RATE: -1 },
    names: ["FLAKE_ANCHOR_RATE"],
  },
  {
    moved: { FLAKE_ANCHOR_RATE: TEST_DIALS.FLAKE_EXCLUSION_RATE },
    names: ["FLAKE_ANCHOR_RATE", "FLAKE_EXCLUSION_RATE"],
  },
  { moved: { PROVEN_SATURATION: 0 }, names: ["PROVEN_SATURATION"] },
  { moved: { BREADTH_SATURATION: -1 }, names: ["BREADTH_SATURATION"] },
  {
    moved: { FRESHNESS_HALF_LIFE_DAYS: 0 },
    names: ["FRESHNESS_HALF_LIFE_DAYS"],
  },
  { moved: { CHURN_HALF_LIFE_DAYS: 0 }, names: ["CHURN_HALF_LIFE_DAYS"] },
  { moved: { FLAKE_HALF_LIFE_RUNS: 0 }, names: ["FLAKE_HALF_LIFE_RUNS"] },
  { moved: { LANES_MAX: 0 }, names: ["LANES_MAX"] },
  { moved: { FULL_LANES_MAX: 0 }, names: ["FULL_LANES_MAX"] },
];

/** What `deriveDials()` throws for `chosen`, or nothing where it does not. */
function refusal(chosen: policy.ChosenDials): string | undefined {
  try {
    policy.deriveDials(chosen);
  } catch (error) {
    if (error instanceof Error) return error.message;
    throw error;
  }
  return undefined;
}

/** The relations a refusal names, one for each it says is broken. */
function brokenIn(message: string): string[] {
  return message.slice(message.indexOf(": ") + 2).split("; ");
}

describe("policy", () => {
  describe("the dial table", () => {
    it("names every dial", () => {
      const missing = DIAL_NAMES.filter((name) => !NAMED_IN_TABLE.has(name));
      expect(missing).toEqual([]);
    });

    it("names nothing that is not a dial", () => {
      const dials = new Set(DIAL_NAMES);
      const strays = TABLE.map((dial) => dial.name).filter((name) =>
        !dials.has(name)
      );
      expect(strays).toEqual([]);
    });

    it("gives each dial the value it is given", () => {
      const moved = policy.dialTable(
        policy.deriveDials({ ...TEST_DIALS, LANES_MAX: 7 }),
        EXCLUDED,
      );
      expect(moved.find((dial) => dial.name === "LANES_MAX")?.value).toBe(7);
      expect(TABLE.find((dial) => dial.name === "LANES_MAX")?.value).toBe(
        TEST_DIALS.LANES_MAX,
      );
    });

    it("counts the members the exclusions it is given name", () => {
      const excluded = new Map<string, CoverageExclusion>([
        ["runtime/memory", { kind: "size", reason: "a reason" }],
      ]);
      const row = (table: readonly policy.Dial[]) =>
        table.find((dial) => dial.name === "EXCLUDED_FROM_COVERAGE_GATE");
      expect(row(policy.dialTable(TEST_DIALS, excluded))?.value).toBe(1);
      expect(row(TABLE)?.value).toBe(EXCLUDED.size);
      expect(row(policy.dialTable(TEST_DIALS, new Map()))?.value).toBe(0);
    });

    it("gives the full run's label as the library's own, whatever the dials", () => {
      const row = TABLE.find((dial) => dial.name === "FULL_RUN_LABEL");
      expect(row?.value).toBe(policy.FULL_RUN_LABEL);
      expect(row?.setBy).toBe("fixed");
      expect(
        TABLE.filter((dial) => dial.setBy === "fixed").map((dial) => dial.name),
      ).toEqual(["FULL_RUN_LABEL"]);
    });

    it("gives every dial a unit and a reason to move it", () => {
      for (const dial of TABLE) {
        expect(dial.unit.length).toBeGreaterThan(0);
        expect(dial.why.length).toBeGreaterThan(0);
      }
    });

    it("lists each dial once", () => {
      expect(NAMED_IN_TABLE.size).toBe(TABLE.length);
    });
  });

  describe("deriveDials()", () => {
    it("computes every dial the table marks derived, and keeps every other", () => {
      // Every dial is moved, so a derived one computed again comes out
      // different from what it was given, and a chosen one does not. The
      // shares that sum to one trade values within their group, so that
      // they go on summing to one.
      const moved: Record<string, number> = Object.fromEntries(
        Object.entries(TEST_DIALS).map(([name, value]) => [name, value + 1]),
      );
      for (const group of SUMMED) {
        group.forEach((name, at) => {
          moved[name] = TEST_DIALS[group[(at + 1) % group.length]!];
        });
      }
      const derived = policy.deriveDials({ ...TEST_DIALS, ...moved });
      const kept = Object.entries(derived).flatMap(([name, value]) =>
        value === moved[name] ? [name] : []
      );
      expect(kept.sort()).toEqual(
        Object.keys(TEST_DIALS).filter((name) => !DERIVED.has(name))
          .sort(),
      );
    });

    it("moves each lane budget with its own bound", () => {
      const dials = policy.deriveDials({
        ...TEST_DIALS,
        LANE_BOUND_SECONDS: 600,
      });
      expect(dials.LANE_BUDGET_SECONDS).toBe(
        600 - dials.LANE_PROLOGUE_SECONDS - dials.LANE_SAFETY_SECONDS,
      );
      expect(dials.MIN_CORRECTION_SPAN_SECONDS).toBe(
        dials.LANE_BUDGET_SECONDS / 10,
      );
      expect(dials.FULL_LANE_BUDGET_SECONDS).toBe(
        TEST_DIALS.FULL_LANE_BUDGET_SECONDS,
      );
    });

    it("returns a complete set of dials unchanged", () => {
      expect(policy.deriveDials(TEST_DIALS)).toEqual(TEST_DIALS);
    });

    it("accepts shares that miss one by floating-point error alone", () => {
      const shares = {
        FILL_VALUE_SHARE: 0.7,
        FILL_DENSITY_SHARE: 0.2,
        FILL_EXPLORATION_SHARE: 0.1,
        VALUE_FLOOR: 0.4,
        WEIGHT_PROVEN: 0.3,
        WEIGHT_BREADTH: 0.2,
        WEIGHT_CHURN: 0.1,
      };
      expect(0.7 + 0.2 + 0.1).not.toBe(1);
      expect(0.4 + 0.3 + 0.2 + 0.1).not.toBe(1);
      expect(policy.deriveDials({ ...TEST_DIALS, ...shares }))
        .toMatchObject(shares);
    });

    describe("refuses dials that break what the code reading them relies on", () => {
      for (const { moved, names } of BREAKS) {
        it(`throws naming ${names.join(", ")}`, () => {
          const message = refusal({ ...TEST_DIALS, ...moved });
          expect(message).toBeDefined();
          expect(brokenIn(message!)).toHaveLength(1);
          for (const name of names) expect(message).toContain(`\`${name}\``);
        });
      }

      it("throws naming each relation broken when several are", () => {
        const message = refusal({
          ...TEST_DIALS,
          LANES_MAX: 0,
          FULL_LANES_MAX: 0,
        });
        expect(brokenIn(message!)).toEqual([
          "`LANES_MAX` is above zero",
          "`FULL_LANES_MAX` is above zero",
        ]);
      });

      it("throws for more lanes in the full run than one job matrix holds", () => {
        expect(refusal({ ...TEST_DIALS, FULL_LANES_MAX: 256 })).toBeUndefined();
        expect(brokenIn(refusal({ ...TEST_DIALS, FULL_LANES_MAX: 257 })!))
          .toEqual([
            "`FULL_LANES_MAX` is at most 256, the most jobs one GitHub job " +
            "matrix holds",
          ]);
      });

      it("throws naming each dial that is not a finite number", () => {
        const message = refusal({
          ...TEST_DIALS,
          FRESHNESS_FLOOR: NaN,
          NEW_REAL_TEST_FAILURE_WEIGHT_PR: Infinity,
        });
        expect(brokenIn(message!)).toEqual([
          "`FRESHNESS_FLOOR` is a finite number",
          "`NEW_REAL_TEST_FAILURE_WEIGHT_PR` is a finite number",
        ]);
      });

      it("throws naming a count that is not a whole number, and only a count", () => {
        expect(brokenIn(
          refusal({ ...TEST_DIALS, MIN_CORRECTION_SAMPLES: 2.5 })!,
        )).toEqual(["`MIN_CORRECTION_SAMPLES` is a whole number"]);
        expect(brokenIn(
          refusal({ ...TEST_DIALS, RENAME_SUGGESTIONS: 2.5 })!,
        )).toEqual(["`RENAME_SUGGESTIONS` is a whole number"]);
        expect(refusal({ ...TEST_DIALS, PROVEN_SATURATION: 2.5 }))
          .toBeUndefined();
      });
    });
  });
});
