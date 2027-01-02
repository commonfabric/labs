/** What the page stores, and the handlers that change it. */

import {
  decode,
  type Default,
  handler,
  type PerSession,
} from "@commonfabric/pattern-language";
import { judge } from "./check.ts";
import { dayNumber } from "./dates.ts";
import {
  entryOf,
  type Kind,
  type Meter,
  type Reading,
  type StartingMeters,
} from "./meter.ts";

export interface State {
  meters: Default<Meter[], StartingMeters>;
  readings: Default<Reading[], []>;

  /** The meter that this tab shows. */
  kind: PerSession<Default<Kind, "Electricity">>;

  // What this tab has changed in the form. Without a change, it is absent, and
  // the form shows what is saved for the day.
  day: PerSession<number | undefined>;
  typed: PerSession<string | undefined>;
  isNew: PerSession<boolean | undefined>;
  oldTyped: PerSession<string | undefined>;

  /**
   * The meter with an open field for the first day of a bill, and the day from
   * when it was opened. The field goes on showing that day. One that comes back
   * while somebody types would make it begin the year again.
   */
  changing: PerSession<Meter | undefined>;
  shownDay: PerSession<Default<string, "">>;

  /** How many of the newest readings the list has turned past. */
  passed: PerSession<Default<number, 0>>;
}

/** The day stays, because people often read all three meters at once. */
export const choose = handler<{ kind: Kind }, State>(({ kind }, s) => {
  s.kind = kind;
  s.typed = undefined;
  s.isNew = undefined;
  s.oldTyped = undefined;
  s.passed = 0;
});

export const typeNumber = handler<{ value: string }, State>((e, s) => {
  s.typed = e.value;
});

export const typeOld = handler<{ value: string }, State>((e, s) => {
  s.oldTyped = e.value;
});

export const setNew = handler<{ isNew: boolean }, State>(({ isNew }, s) => {
  s.isNew = isNew;
});

/** What is typed stays, because some people change the day after the number. */
export const chooseDay = handler<{ value: string }, State>(({ value }, s) => {
  // While somebody types, a date field sends "" and years such as 0202. The form
  // keeps the early years, because a field that gets back another day than it sent
  // begins the year again. `judge` refuses them.
  if (value === "") return;
  const day = decode<Temporal.PlainDate>(value);
  if (day.status !== "fulfilled") throw new Error("Enter a date.");
  s.day = dayNumber(day.value);
});

export const goToToday = handler<void, State>((_, s) => {
  s.day = undefined;
  s.typed = undefined;
  s.isNew = undefined;
  s.oldTyped = undefined;
});

/** Puts a saved reading into the form, to correct it or to remove it. */
export const open = handler<{ reading: Reading }, State>(({ reading }, s) => {
  s.kind = reading.kind;
  s.day = reading.day;
  s.typed = undefined;
  s.isNew = undefined;
  s.oldTyped = undefined;
});

/**
 * Stores the number for the day that the form shows. Saving the same day again
 * corrects it, so a second quick press changes nothing. `sure` is the answer to
 * the question about an odd number.
 */
export const save = handler<{ sure: boolean }, State>(
  ({ sure }, s, { utcDay }) => {
    const kind = s.kind;
    const meter = s.meters.find((row) => row.kind === kind);
    if (meter === undefined) return;
    const day = s.day ?? utcDay;
    const readings = s.readings.filter((row) => row.kind === kind)
      .toSorted((a, b) => a.day - b.day);
    const saved = readings.find((row) => row.day === day);
    const entry = entryOf(
      day,
      saved,
      meter.parts,
      s.typed,
      s.isNew,
      s.oldTyped,
    );
    // `utcDay` is the day in UTC. In Sydney the next day has already begun for
    // half of that day, so that day counts as today too.
    const verdict = judge(entry, readings, meter, utcDay + 1);
    if (verdict.kind === "empty") return;
    if (verdict.kind === "wrong") {
      // The text of an error has to be written here, so it cannot be the text
      // of the verdict. The page shows that one while somebody types.
      throw new Error("Not saved. The line below the number says why.");
    }
    if (verdict.kind === "odd" && !sure) {
      throw new Error(
        "Not saved. Look at the meter again, then say it is right.",
      );
    }
    const { value, oldEnd } = verdict;
    const isNew = entry.isNew;
    if (saved === undefined) {
      // The page opened with 2,700 readings and not with 3,000. So each of the
      // three meters can have 500, which is one a week for more than nine years.
      if (readings.length >= 500) {
        throw new Error("This meter has 500 readings. Remove old ones first.");
      }
      s.readings.push({ kind, day, value, isNew, oldEnd });
    } else {
      saved.value = value;
      saved.isNew = isNew;
      saved.oldEnd = oldEnd;
    }
    // The form goes on to show the saved number.
    s.typed = undefined;
    s.isNew = undefined;
    s.oldTyped = undefined;
  },
);

/** The form keeps the number, so "Save" brings the reading back. */
export const remove = handler<{ reading: Reading }, State>(
  ({ reading }, s) => {
    const { kind, day, value, isNew, oldEnd } = reading;
    const next = s.readings.filter((row) => row.kind === kind)
      .toSorted((a, b) => a.day - b.day)
      .find((row) => row.day > day);
    // Without this reading, the next number would be lower than the one before.
    if (isNew === true && next !== undefined && next.isNew !== true) {
      throw new Error(
        "Later readings are from this new meter. Remove them first.",
      );
    }
    const meter = s.meters.find((row) => row.kind === kind);
    if (meter === undefined) return;
    const entry = entryOf(day, { day, value, isNew, oldEnd }, meter.parts);
    s.kind = kind;
    s.day = day;
    s.typed = entry.text;
    s.isNew = entry.isNew;
    s.oldTyped = entry.oldText;
    s.readings.remove(reading);
  },
);

export const turn = handler<{ by: number }, State>(({ by }, s) => {
  const kind = s.kind;
  const to = s.passed + by;
  const count = s.readings.filter((row) => row.kind === kind).length;
  // A quick second press on "Older" must not leave the list empty.
  if (by > 0 && to >= count) return;
  s.passed = Math.max(0, to);
});

/** Reads "0.34" or "12,50" as hundredths of a cent, or gives `undefined`. */
function readPrice(text: string): number | undefined {
  const match = text.replace("€", "").trim()
    .match(/^(\d{1,4})(?:[.,](\d{1,4}))?$/);
  if (match === null) return undefined;
  return Number(match[1]) * 10000 + Number((match[2] ?? "").padEnd(4, "0"));
}

export const setPrice = handler<{ meter: Meter; value: string }, State>(
  ({ meter, value }) => {
    const price = readPrice(value);
    if (price === undefined) {
      throw new Error("Write a price such as 0.34.");
    }
    meter.price = price;
  },
);

export const setFee = handler<{ meter: Meter; value: string }, State>(
  ({ meter, value }) => {
    const fee = readPrice(value);
    if (fee === undefined) {
      throw new Error("Write an amount such as 12.50, or 0.");
    }
    meter.fee = fee;
  },
);

export const change = handler<{ meter: Meter }, State>(({ meter }, s) => {
  s.changing = meter;
  s.shownDay = meter.billed;
});

export const setBilled = handler<{ meter: Meter; value: string }, State>(
  ({ meter, value }) => {
    if (value === "") return;
    const day = decode<Temporal.PlainDate>(value);
    if (day.status !== "fulfilled") throw new Error("Enter a date.");
    if (day.value.year < 1900) return;
    meter.billed = day.value.toString();
  },
);

/** A wrong number here would make a bill without days, or a very long one. */
export const setMonths = handler<{ meter: Meter; value: string }, State>(
  ({ meter, value }) => {
    const months = [1, 2, 3, 6, 12].find((one) => `${one}` === value);
    if (months === undefined) throw new Error("Choose one of the lengths.");
    meter.months = months;
  },
);

/** The drums on the page should be the drums in the cellar. */
export const setDigits = handler<
  { meter: Meter; whole?: string; parts?: string },
  State
>((e, s) => {
  const { meter } = e;
  const whole = e.whole === undefined ? meter.whole : Number(e.whole);
  const parts = e.parts === undefined ? meter.parts : Number(e.parts);
  if (!Number.isInteger(whole) || whole < 4 || whole > 7) {
    throw new Error("Write 4 to 7 black digits.");
  }
  if (!Number.isInteger(parts) || parts < 0 || parts > 3) {
    throw new Error("Write 0 to 3 red digits.");
  }
  const kind = meter.kind;
  const most = s.readings.filter((row) => row.kind === kind)
    .reduce((most, row) => Math.max(most, row.value, row.oldEnd ?? 0), 0);
  if (most >= 1000 * Math.pow(10, whole)) {
    throw new Error("A saved reading has more digits.");
  }
  meter.whole = whole;
  meter.parts = parts;
});
