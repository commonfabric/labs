/** Checks how measured work is totaled and compared with its limits. */

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  check,
  databaseWork,
  parseLog,
  type Work,
} from "../bench/work-limits.ts";

const work = (changes: Partial<Work> = {}): Work => ({
  rowsRead: 10,
  rowsDecoded: 5,
  steps: 100,
  transactions: 1,
  syncs: 1,
  messages: 3,
  bytes: 1000,
  ...changes,
});

const line = JSON.stringify({
  request: "event",
  rows_read: 1,
  rows_decoded: 2,
  read_steps: 3,
  writer: {
    rows_read: 10,
    rows_decoded: 20,
    read_steps: 30,
    transactions: 3,
    syncs: 4,
  },
});

describe("work-limits", () => {
  describe("databaseWork()", () => {
    it("adds both connections over every request", () => {
      expect(databaseWork(parseLog(line + "\n" + line + "\n"))).toEqual({
        rowsRead: 22,
        rowsDecoded: 44,
        steps: 66,
        transactions: 6,
        syncs: 8,
      });
    });

    it("refuses a log without a counter", () => {
      for (const name of ["rows_read", "rows_decoded", "read_steps"]) {
        const lines = parseLog(line.replace(`"${name}"`, '"other"'));
        expect(() => databaseWork(lines)).toThrow("Missing counter");
      }
      for (const name of ["transactions", "syncs"]) {
        const lines = parseLog(line.replace(`"${name}"`, '"other"'));
        expect(() => databaseWork(lines)).toThrow("Missing " + name);
      }
    });
  });

  describe("check()", () => {
    it("accepts work equal to its limit", () => {
      expect(check({ open: work() }, { open: work() })).toEqual({
        failures: [],
        lower: [],
      });
    });

    it("fails when any exact count rises by one", () => {
      for (const counter of ["transactions", "messages"] as const) {
        const limit = work();
        const now = work({ [counter]: limit[counter] + 1 });
        expect(check({ open: now }, { open: limit }).failures).toEqual([
          `open: ${counter} ${limit[counter]} -> ${limit[counter] + 1}`,
        ]);
      }
    });

    it("allows rows and steps up to 10% above their limit", () => {
      for (const counter of ["rowsRead", "rowsDecoded", "steps"] as const) {
        const limits = { open: work({ [counter]: 70 }) };
        expect(check({ open: work({ [counter]: 77 }) }, limits).failures)
          .toEqual([]);
        expect(check({ open: work({ [counter]: 78 }) }, limits).failures)
          .toEqual([`open: ${counter} 70 -> 78`]);
      }
    });

    it("allows no row above a limit under ten rows", () => {
      const limits = { open: work({ rowsRead: 9 }) };
      expect(check({ open: work({ rowsRead: 10 }) }, limits).failures)
        .toEqual(["open: rowsRead 9 -> 10"]);
    });

    it("allows bytes up to 2% above their limit", () => {
      const limits = { open: work() };
      expect(check({ open: work({ bytes: 1020 }) }, limits).failures)
        .toEqual([]);
      expect(check({ open: work({ bytes: 1021 }) }, limits).failures)
        .toEqual(["open: bytes 1000 -> 1021"]);
    });

    it("allows one more sync for each transaction of the limit", () => {
      const limits = { open: work({ transactions: 2, syncs: 2 }) };
      const failures = (transactions: number, syncs: number) =>
        check({ open: work({ transactions, syncs }) }, limits).failures;
      expect(failures(2, 4)).toEqual([]);
      expect(failures(2, 5)).toEqual(["open: syncs 2 -> 5"]);
      expect(failures(3, 3)).toEqual(["open: transactions 2 -> 3"]);
    });

    it("allows no sync in an action without a transaction", () => {
      const limits = { open: work({ transactions: 0, syncs: 0 }) };
      const now = work({ transactions: 0, syncs: 1 });
      expect(check({ open: now }, limits).failures)
        .toEqual(["open: syncs 0 -> 1"]);
    });

    it("reports lower work without failing", () => {
      const now = work({ rowsRead: 9, bytes: 990 });
      expect(check({ open: now }, { open: work() })).toEqual({
        failures: [],
        lower: ["open: rowsRead 10 -> 9"],
      });
    });

    it("fails when an action and its limit do not match up", () => {
      expect(check({ open: work() }, { search: work() }).failures).toEqual([
        "open: no limit recorded",
        "search: has a limit but was not measured",
      ]);
    });

    it("fails when a limit is not a whole number", () => {
      const { steps: _, ...rest } = work();
      for (const steps of [undefined, null, "Infinity", "100", 100.5]) {
        const limit = { ...rest, steps } as Work;
        expect(check({ open: work() }, { open: limit }).failures)
          .toEqual([`open: steps is not a count: ${steps} -> 100`]);
      }
    });
  });
});
