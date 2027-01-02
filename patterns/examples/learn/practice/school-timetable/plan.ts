/** What is stored for a week at school, and what follows from it. */

import {
  type Clock,
  dateName,
  dayName,
  weekdayName,
  weekdayOf,
} from "./clock.ts";

/**
 * One line of the timetable: the same time on five days. Each day holds the
 * name of a subject, or "" for nothing. A list of five would be shorter, but a
 * starting row cannot hold a list.
 */
export interface Period {
  /** Such as "08:00". */
  from: string;
  to: string;
  monday: string;
  tuesday: string;
  wednesday: string;
  thursday: string;
  friday: string;
}

export interface Subject {
  name: string;
  picture: string;

  /** Its place among the colors in `styles.ts`. */
  color: number;
}

/** Something that is different on one date. */
export interface Change {
  /** In days since 1970. */
  day: number;

  /** Absent if the whole day is free. */
  period?: Period;

  /** What takes the place of the usual lesson, or "" for nothing. */
  subject: string;

  /** Why the day is free, such as "Training day". */
  note: string;
}

/** Something that goes into the bag. */
export interface Thing {
  name: string;

  /** The subject that needs it, or "" for a thing of every day. */
  subject: string;

  /** Only for this date, in days since 1970. */
  day?: number;

  /**
   * The school day that it was packed for last. Nothing has to clear the check
   * marks: on the next day, this number is no longer the day of the list.
   */
  packedFor?: number;
}

export type StartingPeriods = [
  {
    from: "08:00";
    to: "08:45";
    monday: "Math";
    tuesday: "Reading";
    wednesday: "Math";
    thursday: "Science";
    friday: "Reading";
  },
  {
    from: "08:50";
    to: "09:35";
    monday: "Reading";
    tuesday: "Math";
    wednesday: "Reading";
    thursday: "Math";
    friday: "Math";
  },
  {
    from: "09:55";
    to: "10:40";
    monday: "Sports";
    tuesday: "Music";
    wednesday: "Science";
    thursday: "Reading";
    friday: "Music";
  },
  {
    from: "10:45";
    to: "11:30";
    monday: "Sports";
    tuesday: "Spanish";
    wednesday: "History";
    thursday: "Sports";
    friday: "Spanish";
  },
  {
    from: "12:15";
    to: "13:00";
    monday: "History";
    tuesday: "Science";
    wednesday: "Art";
    thursday: "Spanish";
    friday: "History";
  },
  {
    from: "13:05";
    to: "13:50";
    monday: "";
    tuesday: "";
    wednesday: "Art";
    thursday: "";
    friday: "";
  },
];

export type StartingSubjects = [
  { name: "Math"; picture: "📐"; color: 0 },
  { name: "Reading"; picture: "📖"; color: 1 },
  { name: "Science"; picture: "🔬"; color: 2 },
  { name: "Music"; picture: "🎵"; color: 3 },
  { name: "Sports"; picture: "⚽"; color: 4 },
  { name: "Art"; picture: "🎨"; color: 5 },
  { name: "History"; picture: "🏛️"; color: 7 },
  { name: "Spanish"; picture: "💬"; color: 6 },
  { name: "Swimming"; picture: "🏊"; color: 8 },
];

export type StartingThings = [
  { name: "Lunch box"; subject: "" },
  { name: "Water bottle"; subject: "" },
  { name: "Sports shoes"; subject: "Sports" },
  { name: "Recorder"; subject: "Music" },
  { name: "Paint shirt"; subject: "Art" },
  { name: "Swimsuit"; subject: "Swimming" },
  { name: "Towel"; subject: "Swimming" },
];

/** What the timetable says for every week. */
export function usual(period: Period, day: number): string {
  switch (weekdayOf(day)) {
    case 0:
      return period.monday;
    case 1:
      return period.tuesday;
    case 2:
      return period.wednesday;
    case 3:
      return period.thursday;
    case 4:
      return period.friday;
    default:
      return "";
  }
}

/** Whether no day has a lesson at this time. Day 4 was a Monday. */
export function isFree(period: Period): boolean {
  return [4, 5, 6, 7, 8].every((day) => usual(period, day) === "");
}

/** Whether no week has a lesson at this time, and no coming change adds one. */
export function isUnused(
  period: Period,
  changes: readonly Change[],
  today: number,
): boolean {
  return isFree(period) &&
    !changes.some((c) => c.period === period && c.day >= today);
}

/** The change that makes this a day without school, or `undefined`. */
export function dayOff(
  changes: readonly Change[],
  day: number,
): Change | undefined {
  return changes.find((c) => c.day === day && c.period === undefined);
}

/** What happens on this date: the usual lesson, or what takes its place. */
export function lessonOn(
  period: Period,
  day: number,
  changes: readonly Change[],
): string {
  if (dayOff(changes, day) !== undefined) return "";
  const change = changes.find((c) => c.day === day && c.period === period);
  return change === undefined ? usual(period, day) : change.subject;
}

/** Whether this lesson is another one than usual. On a free day, none is. */
export function isChanged(
  period: Period,
  day: number,
  changes: readonly Change[],
): boolean {
  return dayOff(changes, day) === undefined &&
    lessonOn(period, day, changes) !== usual(period, day);
}

/** Whether this is the time of the lesson. */
export function isOn(period: Period, clock: Clock): boolean {
  return period.from <= clock.time && clock.time < period.to;
}

/** The names of the lessons of a day, without the free ones. */
export function lessonsOn(
  periods: readonly Period[],
  changes: readonly Change[],
  day: number,
): string[] {
  return periods.map((period) => lessonOn(period, day, changes))
    .filter((name) => name !== "");
}

/** The lessons of the five days that begin with this Monday. */
export function weekText(
  periods: readonly Period[],
  changes: readonly Change[],
  monday: number,
): string[] {
  return [0, 1, 2, 3, 4].map((place) =>
    lessonsOn(periods, changes, monday + place).join(", ")
  );
}

/** The first day with a lesson, from this day on. */
export function nextSchoolDay(
  periods: readonly Period[],
  changes: readonly Change[],
  from: number,
): number | undefined {
  // A long vacation has many changes. This looks through them once, and not
  // again for each day. Otherwise the page reaches its limit and does not open.
  const free = new Set<number>();
  for (const change of changes) {
    if (change.period === undefined) free.add(change.day);
  }
  // The 100 changes that a page can have are enough for 20 weeks.
  for (let day = from; day < from + 150; day++) {
    if (weekdayOf(day) > 4 || free.has(day)) continue;
    const today = changes.filter((change) => change.day === day);
    if (lessonsOn(periods, today, day).length > 0) return day;
  }
  return undefined;
}

/**
 * The day that the bag is packed for. Until the first lesson begins it is
 * today, so a look in the morning still shows what was packed in the evening.
 */
export function bagDay(
  periods: readonly Period[],
  changes: readonly Change[],
  clock: Clock,
): number | undefined {
  const waiting = periods.some((period) =>
    period.from > clock.time && lessonOn(period, clock.day, changes) !== ""
  );
  const begun = periods.some((period) =>
    period.from <= clock.time && lessonOn(period, clock.day, changes) !== ""
  );
  return waiting && !begun
    ? clock.day
    : nextSchoolDay(periods, changes, clock.day + 1);
}

export function isNeeded(
  thing: Thing,
  day: number | undefined,
  lessons: readonly string[],
): boolean {
  if (day === undefined) return false;
  if (thing.day !== undefined) return thing.day === day;
  return thing.subject === "" || lessons.includes(thing.subject);
}

/** Why a thing is in the list. */
export function reason(thing: Thing): string {
  if (thing.day !== undefined) return "this day only";
  return thing.subject === "" ? "every day" : thing.subject;
}

/** What the board at the top says, such as "Now: Math", and for which day. */
export type Moment = { headline: string; detail: string; day: number };

/**
 * `periods` has to be in the order of their times, and `next` is the result of
 * `bagDay`. When no lesson is left today, that is the next school day.
 */
export function momentOf(
  periods: readonly Period[],
  changes: readonly Change[],
  clock: Clock,
  next: number | undefined,
): Moment {
  const now = periods.find((period) =>
    isOn(period, clock) && lessonOn(period, clock.day, changes) !== ""
  );
  const later = periods.find((period) =>
    period.from > clock.time && lessonOn(period, clock.day, changes) !== ""
  );
  const then = later === undefined
    ? "then school is out"
    : `then ${lessonOn(later, clock.day, changes)} at ${later.from}`;
  if (now !== undefined) {
    return {
      headline: `Now: ${lessonOn(now, clock.day, changes)}`,
      detail: `Until ${now.to}, ${then}`,
      day: clock.day,
    };
  }
  if (later !== undefined) {
    return {
      headline: `Next: ${lessonOn(later, clock.day, changes)}`,
      detail: `Today at ${later.from}`,
      day: clock.day,
    };
  }
  const day = next ?? clock.day;
  const first = periods.find((period) => lessonOn(period, day, changes) !== "");
  if (first === undefined) {
    return { headline: "No lessons", detail: "Nothing is planned", day };
  }
  const name = dayName(day, clock.day);
  return {
    headline: `Next: ${lessonOn(first, day, changes)}`,
    detail: `${name.slice(0, 1).toUpperCase()}${
      name.slice(1)
    }, at ${first.from}`,
    day,
  };
}

/** The sentence below the timetable, or "". */
export function hintFor(
  example: boolean,
  periods: readonly Period[],
  changed: boolean,
): string {
  if (example) return "This week is an example. Press a lesson to change it.";
  if (periods.every((period) => isFree(period))) {
    return "Press a place in the timetable to put a lesson there.";
  }
  return changed ? "A dashed frame is a change for this date only." : "";
}

/** Such as "Swimming instead of Music". */
export function changeText(change: Change): string {
  const period = change.period;
  if (period === undefined) {
    return change.note === "" ? "No school" : `No school, ${change.note}`;
  }
  const before = usual(period, change.day);
  const after = change.subject === "" ? "No lesson" : change.subject;
  return before === ""
    ? `${after} at ${period.from}`
    : `${after} instead of ${before}`;
}

export function changeLine(change: Change): string {
  return `${weekdayName(change.day)}, ${dateName(change.day)}: ${
    changeText(change)
  }`;
}

/** A picture for a new subject, if its name has a known word in it. */
export function pictureFor(name: string): string {
  const known = [
    { word: "math", picture: "📐" },
    { word: "read", picture: "📖" },
    { word: "writ", picture: "✏️" },
    { word: "english", picture: "🔤" },
    { word: "biolog", picture: "🌱" },
    { word: "chem", picture: "🧪" },
    { word: "physics", picture: "🧲" },
    { word: "geo", picture: "🌍" },
    { word: "music", picture: "🎵" },
    { word: "choir", picture: "🎶" },
    { word: "theater", picture: "🎭" },
    { word: "drama", picture: "🎭" },
    { word: "gym", picture: "🤸" },
    { word: "sport", picture: "⚽" },
    { word: "comput", picture: "💻" },
    { word: "cook", picture: "🍳" },
    { word: "trip", picture: "🚌" },
    { word: "french", picture: "🥐" },
  ];
  const text = name.toLowerCase();
  return known.find((one) => text.includes(one.word))?.picture ?? "📘";
}
