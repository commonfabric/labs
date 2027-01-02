/** What the page stores, and the handlers that change it. */

import {
  type Default,
  handler,
  type PatternState,
  type PerSession,
} from "@commonfabric/pattern-language";
import { clockIn, type TimeOfDay } from "./clock.ts";
import type { Medicine, StartingMedicines, Taken } from "./medicine.ts";

export interface State {
  medicines: Default<Medicine[], StartingMedicines>;

  /** The doses taken today and yesterday. `mark` removes older ones. */
  taken: Default<Taken[], []>;

  /**
   * Where the person lives. The page cannot find this out, so it starts with a
   * guess, and shows the time of day there beside the choice.
   */
  zone: Default<string, "America/New_York">;

  /** The medicine whose fields are open in this tab. */
  selected: PerSession<Medicine | undefined>;
}

/**
 * The page sends the day that it showed. Without this, a press just after four
 * in the morning would mark a dose of the new day, which the person did not
 * see.
 */
export const mark = handler<
  { medicine: Medicine; time: TimeOfDay; day: number; taken: boolean },
  State
>((e, s, ctx) => {
  const today = clockIn(s.zone, ctx.time).day;
  if (e.day !== today && e.day !== today - 1) {
    throw new Error("A new day has begun. Look at the page again.");
  }
  // The page never shows older doses, and a list that only grows makes it slow.
  for (const old of s.taken.filter((one) => one.day < today - 1)) {
    s.taken.remove(old);
  }
  const { medicine, time, day } = e;
  const record = s.taken.find((one) =>
    one.medicine === medicine && one.time === time && one.day === day
  );
  const left = medicine.left;
  if (e.taken && record === undefined) {
    // A wrong count must not go below zero.
    const used = Math.min(left ?? 0, medicine.each);
    s.taken.push({ medicine, time, day, used });
    if (left !== undefined) medicine.left = left - used;
  }
  if (!e.taken && record !== undefined) {
    if (left !== undefined) medicine.left = left + record.used;
    s.taken.remove(record);
  }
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

/** The name is enough to start with. The fields for the rest open at once. */
export const add = handler<{ name: string }, State>((e, s) => {
  const name = e.name.trim();
  if (name === "") throw new Error("Enter the name on the box.");
  if (name.length > 60) throw new Error("Use a name of up to 60 characters.");
  if (s.medicines.length >= 30) {
    throw new Error("This page has room for 30 medicines.");
  }
  s.medicines.push({
    name,
    strength: "",
    morning: true,
    noon: false,
    evening: false,
    bedtime: false,
    each: 1,
  });
  s.selected = s.medicines.at(-1);
});

/** Opens the fields of a medicine. `undefined` closes them. */
export const select = handler<{ medicine: Medicine | undefined }, State>(
  (e, s) => {
    s.selected = e.medicine;
  },
);

/** Each field sends only its own text, when the person leaves it. */
export const change = handler<
  {
    medicine: Medicine;
    name?: string;
    strength?: string;
    each?: string;
    left?: string;
  },
  State
>((e, s) => {
  const medicine = e.medicine;
  if (e.name !== undefined) {
    const name = e.name.trim();
    if (name === "" || name.length > 60) {
      throw new Error("Use a name of 1 to 60 characters.");
    }
    medicine.name = name;
  }
  if (e.strength !== undefined) {
    const strength = e.strength.trim();
    if (strength.length > 40) {
      throw new Error("Use up to 40 characters, such as 10 mg.");
    }
    medicine.strength = strength;
  }
  if (e.each !== undefined) {
    const each = Number(e.each);
    // A tablet can be cut into halves and quarters.
    if (!Number.isInteger(each * 4) || each <= 0 || each > 100) {
      throw new Error("Enter how many you take, such as 1 or 0.5.");
    }
    medicine.each = each;
  }
  if (e.left !== undefined) {
    const left = Number(e.left);
    if (!Number.isInteger(left * 4) || left < 0 || left > 10000) {
      throw new Error("Enter how many you have, such as 30.");
    }
    // An empty field means that nobody has counted them.
    medicine.left = e.left.trim() === "" ? undefined : left;
    // Somebody has just counted them. So when a mark from before is taken back,
    // nothing may be added to this count.
    for (const one of s.taken.filter((one) => one.medicine === medicine)) {
      one.used = 0;
    }
  }
  medicine.example = false;
});

export const plan = handler<
  { medicine: Medicine; time: TimeOfDay; on: boolean },
  State
>(({ medicine, time, on }) => {
  switch (time) {
    case "Morning":
      medicine.morning = on;
      break;
    case "Noon":
      medicine.noon = on;
      break;
    case "Evening":
      medicine.evening = on;
      break;
    case "Bedtime":
      medicine.bedtime = on;
      break;
  }
  medicine.example = false;
});

/** Takes out a medicine for good, with the doses that refer to it. */
function erase(s: PatternState<State>, medicine: Medicine): void {
  for (const one of s.taken.filter((one) => one.medicine === medicine)) {
    s.taken.remove(one);
  }
  s.medicines.remove(medicine);
}

function eraseRemoved(s: PatternState<State>): void {
  for (const medicine of s.medicines.filter((m) => m.removed === true)) {
    erase(s, medicine);
  }
}

export const remove = handler<{ medicine: Medicine }, State>((e, s) => {
  // A second press must not erase it.
  if (e.medicine.removed === true) return;
  eraseRemoved(s);
  e.medicine.removed = true;
  s.selected = undefined;
});

export const undo = handler<void, State>((_, s) => {
  for (const medicine of s.medicines) medicine.removed = false;
});

export const forget = handler<void, State>((_, s) => {
  eraseRemoved(s);
});

export const clearExamples = handler<void, State>((_, s) => {
  s.selected = undefined;
  for (const medicine of s.medicines.filter((m) => m.example === true)) {
    erase(s, medicine);
  }
});
