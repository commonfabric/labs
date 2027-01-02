/** What the page stores, and the handlers that change it. */

import {
  type Default,
  handler,
  type PatternState,
  type PerSession,
} from "@commonfabric/pattern-language";
import { clockIn, minutesOf, textOf, weekdayOf } from "./clock.ts";
import {
  bagDay,
  type Change,
  dayOff,
  isUnused,
  type Period,
  pictureFor,
  type StartingPeriods,
  type StartingSubjects,
  type StartingThings,
  type Subject,
  type Thing,
  usual,
} from "./plan.ts";

export interface State {
  title: Default<string, "School week">;
  periods: Default<Period[], StartingPeriods>;
  subjects: Default<Subject[], StartingSubjects>;
  things: Default<Thing[], StartingThings>;
  changes: Default<Change[], []>;

  /** Whether the lessons are still those that came with a new page. */
  example: Default<boolean, true>;

  /**
   * Where the school is. The page cannot find this out, so it starts with a
   * guess, and the board names the town and the time there.
   */
  zone: Default<string, "America/New_York">;

  // What this tab shows.
  /** How many weeks after the present one. */
  weeks: PerSession<Default<number, 0>>;
  /** The day whose fields are open, in days since 1970, or 0. */
  openDay: PerSession<Default<number, 0>>;
  /** The lesson of that day. Without it, the fields are for the whole day. */
  openPeriod: PerSession<Period | undefined>;
  /** Whether a press on a subject changes one date, and not every week. */
  once: PerSession<Default<boolean, false>>;
  /** Whether each thing has a button that takes it off the list. */
  removing: PerSession<Default<boolean, false>>;
  /** Whether each line without a lesson has a button that removes it. */
  removingTime: PerSession<Default<boolean, false>>;
  /** Whether a new thing is for every day, and not only for the next one. */
  daily: PerSession<Default<boolean, false>>;
}

/** Refuses a day that no button sends. */
function checkDay(day: number, today: number): void {
  if (!Number.isInteger(day) || day < today - 7 || day > today + 400) {
    throw new Error("Choose a day in this week or in the next year.");
  }
  if (weekdayOf(day) > 4) {
    throw new Error("Choose a day from Monday to Friday.");
  }
}

/** Changes and things for dates that are over are of no use any more. */
function forgetOld(s: PatternState<State>, today: number): void {
  for (const old of s.changes.filter((c) => c.day < today - 7)) {
    s.changes.remove(old);
  }
  for (const old of s.things.filter((t) => (t.day ?? today) < today)) {
    s.things.remove(old);
  }
}

function setUsual(period: Period, day: number, subject: string): void {
  switch (weekdayOf(day)) {
    case 0:
      period.monday = subject;
      break;
    case 1:
      period.tuesday = subject;
      break;
    case 2:
      period.wednesday = subject;
      break;
    case 3:
      period.thursday = subject;
      break;
    default:
      period.friday = subject;
  }
}

/** A change to what the timetable says for every week is a change no more. */
function forgetEqual(s: PatternState<State>): void {
  for (
    const old of s.changes.filter((c) =>
      c.period !== undefined && c.subject === usual(c.period, c.day)
    )
  ) {
    s.changes.remove(old);
  }
}

/**
 * Puts a subject at a place in the timetable, for every week or for one date. A
 * name that is not in the list yet becomes a new subject. "" is a free lesson.
 */
export const setLesson = handler<
  { period: Period; day: number; subject: string; once: boolean },
  State
>(({ period, day, subject, once }, s, { time }) => {
  const today = clockIn(s.zone, time).day;
  checkDay(day, today);
  const typed = subject.trim();
  if (typed.length > 24) throw new Error("Use a name of up to 24 letters.");
  const known = s.subjects.find((one) =>
    one.name.toLowerCase() === typed.toLowerCase()
  );
  const name = known?.name ?? typed;
  if (known === undefined && name !== "") {
    if (s.subjects.length >= 30) {
      throw new Error("This page has room for 30 subjects.");
    }
    // The first color that no other subject has.
    const free = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9].find((color) =>
      !s.subjects.some((one) => one.color === color)
    );
    s.subjects.push({
      name,
      picture: pictureFor(name),
      color: free ?? s.subjects.length % 10,
    });
  }
  if (!once) {
    setUsual(period, day, name);
    forgetEqual(s);
    s.example = false;
    return;
  }
  forgetOld(s, today);
  const change = s.changes.find((c) => c.day === day && c.period === period);
  if (name === usual(period, day)) {
    if (change !== undefined) s.changes.remove(change);
  } else if (change !== undefined) {
    change.subject = name;
  } else {
    if (s.changes.length >= 100) {
      throw new Error("This page has room for 100 changes.");
    }
    s.changes.push({ day, period, subject: name, note: "" });
  }
});

/** A subject with a typing mistake stays in the list until this. */
export const tidySubjects = handler<void, State>((_, s) => {
  const used = new Set<string>();
  for (const period of s.periods) {
    for (const day of [4, 5, 6, 7, 8]) used.add(usual(period, day));
  }
  for (const change of s.changes) used.add(change.subject);
  for (const thing of s.things) used.add(thing.subject);
  for (const old of s.subjects.filter((one) => !used.has(one.name))) {
    s.subjects.remove(old);
  }
});

/** Marks days without school, or takes that back. */
export const setDaysOff = handler<{ days: number[]; off: boolean }, State>(
  ({ days, off }, s, { time }) => {
    const today = clockIn(s.zone, time).day;
    if (days.length > 5) throw new Error("Choose the days of one week.");
    forgetOld(s, today);
    for (const day of days) {
      checkDay(day, today);
      const change = dayOff(s.changes, day);
      if (!off && change !== undefined) s.changes.remove(change);
      if (off && change === undefined) {
        if (s.changes.length >= 100) {
          throw new Error("This page has room for 100 changes.");
        }
        s.changes.push({ day, subject: "", note: "" });
      }
    }
  },
);

export const setNote = handler<{ change: Change; note: string }, State>((e) => {
  const note = e.note.trim();
  if (note.length > 60) throw new Error("Use up to 60 letters.");
  e.change.note = note;
});

/** Adds a thing for a subject, for one date, or else for every day. */
export const addThing = handler<
  { name: string; subject?: string; day?: number },
  State
>(({ name, subject = "", day }, s, { time }) => {
  const today = clockIn(s.zone, time).day;
  const thing = name.trim();
  if (thing === "") throw new Error("Write what goes into the bag.");
  if (thing.length > 40) throw new Error("Use up to 40 letters.");
  if (day !== undefined) checkDay(day, today);
  if (subject !== "" && !s.subjects.some((one) => one.name === subject)) {
    throw new Error("Choose a subject of this page.");
  }
  forgetOld(s, today);
  if (s.things.length >= 100) {
    throw new Error("This page has room for 100 things.");
  }
  s.things.push({ name: thing, subject, day });
});

/**
 * The page sends the day that its list is for. Without this, a press at the
 * moment when school begins would check a thing for the next day.
 */
export const pack = handler<
  { thing: Thing; day: number; packed: boolean },
  State
>(({ thing, day, packed }, s, { time }) => {
  if (day !== bagDay(s.periods, s.changes, clockIn(s.zone, time))) {
    throw new Error("The list is for another day now. Look at it again.");
  }
  thing.packedFor = packed ? day : undefined;
});

export const askWhat = handler<{ removing: boolean }, State>((e, s) => {
  s.removing = e.removing;
});

/**
 * The next thing moves up to where the button was. All these buttons go away
 * with it, so a double click does not remove the next thing too.
 */
export const removeThing = handler<{ thing: Thing }, State>(({ thing }, s) => {
  s.things.remove(thing);
  s.removing = false;
});

export const chooseDaily = handler<{ daily: boolean }, State>((e, s) => {
  s.daily = e.daily;
});

/**
 * Opens the fields of a lesson or of a day. If the lesson has a change for this
 * date, a press on a subject goes on changing this date.
 */
export const open = handler<{ day: number; period?: Period }, State>(
  ({ day, period }, s) => {
    s.openDay = day;
    s.openPeriod = period;
    s.once = s.changes.some((c) => c.day === day && c.period === period);
    s.removing = false;
  },
);

export const close = handler<void, State>((_, s) => {
  s.openDay = 0;
  s.openPeriod = undefined;
  s.removing = false;
});

/** Goes to the week of a change and opens its fields. */
export const show = handler<{ change: Change; weeks: number }, State>(
  ({ change, weeks }, s) => {
    s.weeks = weeks;
    s.openDay = change.day;
    s.openPeriod = change.period;
    s.once = true;
    s.removing = false;
  },
);

export const turn = handler<{ weeks: number }, State>(({ weeks }, s) => {
  if (weeks < 0 || weeks > 52) return;
  s.weeks = weeks;
  s.openDay = 0;
  s.openPeriod = undefined;
});

export const chooseOnce = handler<{ once: boolean }, State>((e, s) => {
  s.once = e.once;
});

/** Takes the example lessons away. The subjects stay, to choose from. */
export const startEmpty = handler<void, State>((_, s) => {
  if (!s.example) return;
  for (const period of s.periods) {
    // Day 4 was a Monday.
    for (const day of [4, 5, 6, 7, 8]) setUsual(period, day, "");
  }
  forgetEqual(s);
  s.example = false;
});

export const rename = handler<{ value: string }, State>(({ value }, s) => {
  const title = value.trim();
  if (title.length > 40) throw new Error("Use up to 40 letters.");
  s.title = title === "" ? "School week" : title;
});

/**
 * Asks for the time there first. For a zone that does not exist this fails, and
 * nothing is stored. A stored one would close the page for good, because the
 * page needs the time there too.
 */
export const move = handler<{ zone: string }, State>(({ zone }, s, ctx) => {
  clockIn(zone, ctx.time);
  s.zone = zone;
});

export const setTime = handler<
  { period: Period; from?: string; to?: string },
  State
>(({ period, from = period.from, to = period.to }) => {
  // A time field sends "" while somebody types.
  if (from === "" || to === "") return;
  if (!/^([01]\d|2[0-3]):[0-5]\d$/.test(from)) throw new Error("Enter a time.");
  if (!/^([01]\d|2[0-3]):[0-5]\d$/.test(to)) throw new Error("Enter a time.");
  period.from = from;
  period.to = to;
});

/** The next lesson begins five minutes after the last one. */
export const addPeriod = handler<void, State>((_, s) => {
  if (s.periods.length >= 12) {
    throw new Error("This page has room for 12 lessons a day.");
  }
  const end = s.periods.reduce(
    (last, period) => period.to > last ? period.to : last,
    "07:55",
  );
  const from = Math.min(minutesOf(end) + 5, 23 * 60);
  s.periods.push({
    from: textOf(from),
    to: textOf(from + 45),
    monday: "",
    tuesday: "",
    wednesday: "",
    thursday: "",
    friday: "",
  });
});

export const askTime = handler<{ removing: boolean }, State>((e, s) => {
  s.removingTime = e.removing;
});

/**
 * Only for a line without a lesson, so nothing can get lost. The buttons go
 * away here too, or a double click would also remove the next line.
 */
export const removePeriod = handler<{ period: Period }, State>((e, s, ctx) => {
  const period = e.period;
  if (!isUnused(period, s.changes, clockIn(s.zone, ctx.time).day)) {
    throw new Error("Take the lessons out of this line first.");
  }
  s.removingTime = false;
  for (const change of s.changes.filter((c) => c.period === period)) {
    s.changes.remove(change);
  }
  s.openDay = 0;
  s.openPeriod = undefined;
  s.periods.remove(period);
});
