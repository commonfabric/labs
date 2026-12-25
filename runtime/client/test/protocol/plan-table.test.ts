import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  readPlanTable,
  writePlanTable,
} from "../../src/protocol/plan-table.ts";

const plans = new Map([
  ["22".repeat(32), Uint8Array.of(1, 2, 3)],
  ["11".repeat(32), new Uint8Array()],
]);

describe("plan-table", () => {
  describe("readPlanTable()", () => {
    it("returns the plans in the order of the table", () => {
      const read = readPlanTable(writePlanTable(plans));

      expect([...read]).toEqual([...plans]);
    });

    it("returns no plans for an empty table and an empty field", () => {
      expect(readPlanTable(writePlanTable(new Map())).size).toBe(0);
      expect(readPlanTable(new Uint8Array()).size).toBe(0);
    });

    it("throws given a truncated table, trailing bytes or a repeated plan", () => {
      const table = writePlanTable(plans);
      const twice = Uint8Array.of(
        2,
        0,
        0,
        0,
        ...new Uint8Array(36),
        ...new Uint8Array(36),
      );

      expect(() => readPlanTable(table.slice(0, -1))).toThrow(RangeError);
      expect(() => readPlanTable(Uint8Array.of(...table, 0))).toThrow(
        TypeError,
      );
      expect(() => readPlanTable(twice)).toThrow("Duplicate plan");
    });
  });
});
