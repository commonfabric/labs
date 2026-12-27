import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  CHRISTMAS,
  place,
  placeOfDate,
  placeOfDay,
  weekName,
  WEEKS,
} from "./calendar.ts";
import { pasteProblem, readLines } from "./station.ts";

describe("calendar", () => {
  describe("placeOfDate()", () => {
    it("returns the place of a week that starts on the date", () => {
      expect(placeOfDate(1961, 7, 1)).toBe(0);
      expect(placeOfDate(1978, 12, 23)).toBe(place(1978, CHRISTMAS));
    });

    it("returns -1 for a date on which no week starts", () => {
      expect(placeOfDate(1978, 12, 24)).toBe(-1);
      expect(placeOfDate(1972, 2, 29)).toBe(-1);
      expect(placeOfDate(1961, 6, 23)).toBe(-1);
    });

    it("returns -1 for a part that is not a number", () => {
      expect(placeOfDate(NaN, 12, 23)).toBe(-1);
      expect(placeOfDate(1978, NaN, 23)).toBe(-1);
      expect(placeOfDate(1978, 12, NaN)).toBe(-1);
    });
  });

  describe("placeOfDay()", () => {
    it("puts a leap day into the week from February 24 to March 2", () => {
      const week = placeOfDate(1972, 2, 24);
      expect(weekName(1971, week % WEEKS)).toBe("February 24 to March 2, 1972");
      expect(placeOfDay("1972-02-29")).toBe(week);
      expect(placeOfDay("1972-03-02")).toBe(week);
      expect(placeOfDay("1972-03-03")).toBe(week + 1);
    });

    it("puts the last eight days of a winter into one week", () => {
      expect(weekName(1971, WEEKS - 1)).toBe("June 23 to 30, 1972");
      expect(placeOfDay("1972-06-30")).toBe(place(1971, WEEKS - 1));
      expect(placeOfDay("1972-07-01")).toBe(place(1972, 0));
    });
  });
});

describe("pasteProblem()", () => {
  it("names a line whose year is not a number", () => {
    const lines = "1961-07-01 12.9 0\n19x1-07-08 14.1 0";
    expect(pasteProblem(readLines(lines), 0))
      .toBe("This line is unclear: 19x1-07-08 14.1 0");
  });
});
