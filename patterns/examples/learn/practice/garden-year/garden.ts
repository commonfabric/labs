/** The garden year: its weeks, and what a crop needs next. */

import type { Crop, Step } from "./crops.ts";

/** The last frost is in this week of the garden year, which begins with week 0. */
export const FROST_WEEK = 20;

/** What a crop needs next, from the week `from` until before the week `end`. */
type Job = { step: Step; from: number; end: number };

/** One garden year: 52 or 53 weeks that begin 20 weeks before the last frost. */
export interface GardenYear {
  frost: Temporal.PlainDate;
  start: Temporal.PlainDate;

  /** The start of the garden year after this one. */
  next: Temporal.PlainDate;

  /** The present week, from 0 to 51. */
  week: number;
}

/** The runtime counts days from the start of 1970. This makes one a date. */
export function dateOf(utcDay: number): Temporal.PlainDate {
  return new Temporal.PlainDate(1970, 1, 1).add({ days: utcDay });
}

/** February 29 becomes February 28 in a year that has no such day. */
function frostIn(year: number, month: number, day: number) {
  const length = new Temporal.PlainDate(year, month, 1).daysInMonth;
  return new Temporal.PlainDate(year, month, Math.min(day, length));
}

function startOf(year: number, month: number, day: number) {
  return frostIn(year, month, day).subtract({ weeks: FROST_WEEK });
}

/**
 * The garden year that `today` belongs to. With a last frost in October, it
 * begins in May and crosses the turn of the calendar year.
 */
export function gardenYear(
  month: number,
  day: number,
  today: Temporal.PlainDate,
): GardenYear {
  let year = today.year + 1;
  while (
    Temporal.PlainDate.compare(startOf(year, month, day), today) > 0
  ) year--;
  const start = startOf(year, month, day);
  const days = start.until(today).days;
  return {
    frost: frostIn(year, month, day),
    start,
    next: startOf(year + 1, month, day),
    // The one or two days after 52 weeks belong to the last week.
    week: Math.min(51, Math.floor(days / 7)),
  };
}

/** The first day of a week. Week 52 and later are in the next garden year. */
export function firstDay(garden: GardenYear, week: number) {
  return week < 52
    ? garden.start.add({ weeks: week })
    : garden.next.add({ weeks: week - 52 });
}

/** The step of this garden year. A step from before its start does not count. */
export function stepOf(crop: Crop, garden: GardenYear): Step | undefined {
  if (crop.since === undefined) return undefined;
  const old = Temporal.PlainDate.compare(crop.since, garden.start) < 0;
  return old ? undefined : crop.step;
}

/**
 * The weeks by which a crop came into the garden later than planned. Sowing in
 * pots always comes before the week of planting out, and so gives zero.
 */
export function weeksLate(crop: Crop, garden: GardenYear): number {
  const started = stepOf(crop, garden) !== undefined;
  if (!started || crop.since === undefined) return 0;
  const week = Math.floor(garden.start.until(crop.since).days / 7);
  return Math.max(0, week - (crop.plant ?? crop.sow));
}

/** What a crop needs next, and in which weeks. */
export function nextJob(crop: Crop, garden: GardenYear): Job {
  const step = stepOf(crop, garden);
  // What came into the garden late is ripe later too.
  const ripe = crop.pick + weeksLate(crop, garden);
  const over = Math.max(crop.pickEnd, ripe + 3);
  if (step === undefined) {
    if (garden.week < crop.sowEnd) {
      return { step: "sown", from: crop.sow, end: crop.sowEnd };
    }
    // It is too late to sow. But a market sells young plants for four weeks.
    if (crop.plant !== undefined && garden.week < crop.plant + 4) {
      return {
        step: "planted",
        from: crop.plant,
        end: crop.plant + 4,
      };
    }
  } else if (step !== "harvested" && garden.week < over) {
    if (step === "sown" && crop.plant !== undefined) {
      // The pots can still go out after that, and the sooner the better.
      const end = Math.max(crop.plant + 4, garden.week + 1);
      return { step: "planted", from: crop.plant, end };
    }
    return { step: "harvested", from: ripe, end: over };
  }
  const { sow, sowEnd } = crop;
  return { step: "sown", from: sow + 52, end: sowEnd + 52 };
}

/** The step before, for a person who pressed a button too early. */
export function stepBefore(crop: Crop): Step | undefined {
  if (crop.step === "harvested") {
    return crop.plant === undefined ? "sown" : "planted";
  }
  return crop.step === "planted" ? "sown" : undefined;
}

/** When a job can begin or, if its time has come, its last day. */
export function whenText(from: number, end: number, garden: GardenYear) {
  return from <= garden.week
    ? `until ${inWords(firstDay(garden, end).subtract({ days: 1 }))}`
    : `from ${inWords(firstDay(garden, from))}`;
}

/** Such as "March 2". */
export function inWords(date: Temporal.PlainDate): string {
  const names =
    "January February March April May June July August September October November December";
  return `${names.split(" ")[date.month - 1] ?? ""} ${date.day}`;
}

/** What to do, such as "Sow indoors". */
export function taskName(crop: Crop, step: Step): string {
  switch (step) {
    case "sown":
      return crop.plant === undefined ? "Sow outdoors" : "Sow indoors";
    case "planted":
      return "Plant out";
    case "harvested":
      return "Harvest";
  }
}

/** The button that says that a step is done. */
export function doneName(step: Step): string {
  switch (step) {
    case "sown":
      return "Sown";
    case "planted":
      return "Planted out";
    case "harvested":
      return "All picked";
  }
}

/** The plan of a crop in one or two sentences, with dates. */
export function planText(crop: Crop, garden: GardenYear): string {
  const sow = inWords(firstDay(garden, crop.sow));
  const last = inWords(firstDay(garden, crop.sowEnd).subtract({ days: 1 }));
  const pick = firstDay(garden, crop.pick + weeksLate(crop, garden));
  const plant = crop.plant === undefined
    ? ""
    : ` Plant out from ${inWords(firstDay(garden, crop.plant))}.`;
  return `${taskName(crop, "sown")} from ${sow} to ${last}.${plant} Harvest ${
    weeksLate(crop, garden) > 0 ? "later than planned, " : ""
  }from ${inWords(pick)}.`;
}
