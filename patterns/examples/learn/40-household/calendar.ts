/** A small calendar: things that happen every week, and things on one day. */

import { type Default, handler } from "@commonfabric/pattern-language";

import type { Evening } from "../14-week-of-meals/dinners.ts";

export interface Entry {
  title: string;

  /** Such as "16:30", or "" for the whole day. */
  time: string;

  /** An entry for every week has a weekday. */
  weekday?: Evening;

  /** An entry for one day has this instead: the days since 1970. */
  day?: number;
}

export interface State {
  /** Where the home is, because a day begins there at another time. */
  zone: Default<string, "Europe/London">;

  /** A new household starts with one thing for each day of the week. */
  entries: Default<Entry[], [
    { title: "Paper and glass go out"; time: "07:00"; weekday: "Monday" },
    { title: "Swimming lesson"; time: "16:30"; weekday: "Tuesday" },
    { title: "Library books are due"; time: ""; weekday: "Wednesday" },
    { title: "Choir"; time: "19:00"; weekday: "Thursday" },
    { title: "Movie on the sofa"; time: "20:00"; weekday: "Friday" },
    { title: "Farmers market"; time: "09:30"; weekday: "Saturday" },
    { title: "Call Grandma"; time: "17:00"; weekday: "Sunday" },
  ]>;
}

export function weekdayOf(day: number): Evening {
  // Day 0 was January 1, 1970, a Thursday.
  switch (day % 7) {
    case 0:
      return "Thursday";
    case 1:
      return "Friday";
    case 2:
      return "Saturday";
    case 3:
      return "Sunday";
    case 4:
      return "Monday";
    case 5:
      return "Tuesday";
    default:
      return "Wednesday";
  }
}

export function happensOn(entry: Entry, day: number): boolean {
  return entry.day === undefined
    ? entry.weekday === weekdayOf(day)
    : entry.day === day;
}

/** The number of the day in its month. */
export function dateOf(day: number): number {
  return new Temporal.PlainDate(1970, 1, 1).add({ days: day }).day;
}

export function monthOf(day: number): string {
  const names =
    "January February March April May June July August September October November December";
  const date = new Temporal.PlainDate(1970, 1, 1).add({ days: day });
  return names.split(" ")[date.month - 1] ?? "";
}

/**
 * The day on a clock in the time zone of the home, counted as `utcDay` counts
 * days. In California, `utcDay` is already tomorrow when dinner is cooked.
 */
export function dayIn(zone: string, now: number): number {
  const time = Temporal.Instant.fromEpochMilliseconds(now * 1000)
    .toZonedDateTimeISO(zone);
  return new Temporal.PlainDate(1970, 1, 1).until(time.toPlainDate()).days;
}

/**
 * Takes the time off the front of a line such as "9:30 Dentist" or "3pm Choir".
 * A line without a time is for the whole day.
 */
function readEntry(line: string): { time: string; title: string } {
  const all = { time: "", title: line.trim() };
  const found = all.title.match(
    /^(\d{1,2})(?:[:.]([0-5]\d))?\s*([ap]m)?(?:\s+(.*))?$/i,
  );
  if (found === null) return all;
  const half = (found[3] ?? "").toLowerCase();
  const minutes = found[2] ?? "";
  // "3 friends for lunch" begins with a number and not with a time.
  if (minutes === "" && half === "") return all;
  const hour = Number(found[1]);
  if (half === "" ? hour > 23 : hour < 1 || hour > 12) return all;
  const hours = half === "" ? hour : half === "am" ? hour % 12 : hour % 12 + 12;
  return {
    time: `${`${hours}`.padStart(2, "0")}:${minutes === "" ? "00" : minutes}`,
    title: (found[4] ?? "").trim(),
  };
}

/**
 * Asks for the date there first. For a place that does not exist this fails, so
 * nothing is stored. Otherwise the page would fail, for everybody.
 */
export const moveHome = handler<{ zone: string }, State>(
  ({ zone }, s, { time }) => {
    dayIn(zone, time);
    s.zone = zone;
  },
);

/** Sorts entries by time, those for the whole day first. */
export function byTime(a: Entry, b: Entry): number {
  return a.time < b.time ? -1 : a.time > b.time ? 1 : 0;
}

export const addEntry = handler<
  { line: string; day: number; weekly: boolean },
  State
>(({ line, day, weekly }, s) => {
  const { time, title } = readEntry(line);
  if (title === "") throw new Error("Write what happens on this day.");
  if (weekly) {
    s.entries.push({ title, time, weekday: weekdayOf(day) });
  } else {
    s.entries.push({ title, time, day });
  }
});

export const removeEntry = handler<{ entry: Entry }, State>(({ entry }, s) => {
  s.entries.remove(entry);
});
