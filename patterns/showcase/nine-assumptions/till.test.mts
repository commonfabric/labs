import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { countOf } from "./calendar.ts";
import { takeOf } from "./till.ts";

const NOTHING = { day: 0, amount: 0 };

describe("takeOf()", () => {
  it("returns the day and the amount of a line", () => {
    expect(takeOf("2026-12-21;148;1032.50"))
      .toEqual({ day: 20808, amount: 1032.5 });
    expect(takeOf("2026-12-21; 148; 1032,50 "))
      .toEqual({ day: 20808, amount: 1032.5 });
  });

  it("returns a day on which the shop took nothing", () => {
    expect(takeOf("2026-12-25;0;0.00")).toEqual({ day: 20812, amount: 0 });
  });

  it("returns day 0 for a line without a finite amount from zero up", () => {
    for (const amount of ["", ";", ";  ", ";-3", ";Infinity", ";1e999", ";x"]) {
      expect(takeOf(`2026-12-21;148${amount}`)).toEqual(NOTHING);
    }
  });

  it("returns day 0 for a date that is not in the calendar", () => {
    for (const day of ["2026-04-31", "2026-02-29", "2026-02-30", "Total"]) {
      expect(takeOf(`${day};148;1032.50`)).toEqual(NOTHING);
    }
  });

  it("returns the last day of each month", () => {
    for (
      const day of ["2026-02-28", "2028-02-29", "2026-04-30", "2026-12-31"]
    ) {
      expect(takeOf(`${day};148;9`)).toEqual({ day: countOf(day), amount: 9 });
      expect(countOf(day)).toBeGreaterThan(0);
    }
  });
});
