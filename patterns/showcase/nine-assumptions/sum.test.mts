import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { BREAD, BUYERS, COFFEE, LOAF, PASSERS, sumOf, WEEKEND } from "./sum.ts";

/** 100 customers on a weekday, who each spend one euro. */
function week(weekend: number) {
  return sumOf([
    { slot: PASSERS, value: 1000, spread: 0 },
    { slot: BUYERS, value: 10, spread: 0 },
    { slot: COFFEE, value: 1, spread: 0 },
    { slot: BREAD, value: 0, spread: 0 },
    { slot: LOAF, value: 4, spread: 0 },
    { slot: WEEKEND, value: weekend, spread: 0 },
  ]);
}

describe("sumOf()", () => {
  it("counts seven equal days when a weekend day is like a weekday", () => {
    expect(week(0).outlook.start).toBeCloseTo(700);
  });

  it("adds what a weekend day brings in on top of a weekday", () => {
    expect(week(35).outlook.start).toBeCloseTo(770);
  });

  it("says what one more percent on weekend days adds", () => {
    expect(week(35).weekend).toBeCloseTo(
      week(36).outlook.start - week(35).outlook.start,
    );
  });
});
