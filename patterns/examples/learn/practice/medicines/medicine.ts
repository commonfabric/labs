/** What is stored for a medicine, and what follows from it. */

import type { TimeOfDay } from "./clock.ts";

export interface Medicine {
  name: string;

  /** What is in one of them, as on the box, such as "10 mg". */
  strength: string;

  // When it is taken, every day. A starting row can hold flags, and no list.
  morning: boolean;
  noon: boolean;
  evening: boolean;
  bedtime: boolean;

  /** How many are taken each time. It can be a half or a quarter. */
  each: number;

  /** How many are left, or absent if nobody has counted them. */
  left?: number;

  /**
   * The page leaves out a removed medicine. Its row stays until the next one is
   * removed, so that `undo` brings it back with the doses that refer to it.
   */
  removed?: boolean;

  /** Whether it came with a new page, and nobody has changed it. */
  example?: boolean;
}

/** One dose that was taken. */
export interface Taken {
  medicine: Medicine;
  time: TimeOfDay;

  /** The day that it belongs to, in days since 1970. */
  day: number;

  /** What it took from the supply. Taking the mark back returns this. */
  used: number;
}

export type StartingMedicines = [
  {
    name: "Iron";
    strength: "14 mg";
    morning: true;
    noon: false;
    evening: true;
    bedtime: false;
    each: 1;
    left: 9;
    example: true;
  },
  {
    name: "Allergy tablets";
    strength: "10 mg";
    morning: true;
    noon: false;
    evening: false;
    bedtime: false;
    each: 1;
    left: 17;
    example: true;
  },
  {
    name: "Vitamin D";
    strength: "1000 IU";
    morning: false;
    noon: true;
    evening: false;
    bedtime: false;
    each: 1;
    left: 76;
    example: true;
  },
  {
    name: "Magnesium";
    strength: "150 mg";
    morning: false;
    noon: false;
    evening: false;
    bedtime: true;
    each: 2;
    left: 46;
    example: true;
  },
];

export function isPlanned(medicine: Medicine, time: TimeOfDay): boolean {
  switch (time) {
    case "Morning":
      return medicine.morning;
    case "Noon":
      return medicine.noon;
    case "Evening":
      return medicine.evening;
    case "Bedtime":
      return medicine.bedtime;
  }
}

/** Whether `taken`, which holds the doses of one day, has this one. */
export function isTaken(
  taken: Taken[],
  medicine: Medicine,
  time: TimeOfDay,
): boolean {
  return taken.some((one) => one.medicine === medicine && one.time === time);
}

/** A dose that was taken stays on the page when its time is changed later. */
export function isShown(
  taken: Taken[],
  medicine: Medicine,
  time: TimeOfDay,
): boolean {
  return medicine.removed !== true &&
    (isPlanned(medicine, time) || isTaken(taken, medicine, time));
}

/** How many of it one day needs. */
function perDay(m: Medicine): number {
  const times = (m.morning ? 1 : 0) + (m.noon ? 1 : 0) + (m.evening ? 1 : 0) +
    (m.bedtime ? 1 : 0);
  return m.each * times;
}

/** Whether the supply lasts less than a week. */
export function isLow(medicine: Medicine): boolean {
  return medicine.left !== undefined &&
    medicine.left < 7 * perDay(medicine);
}

/** How long the supply lasts, in whole days. */
export function lasts(medicine: Medicine): string {
  const left = medicine.left;
  if (perDay(medicine) === 0) return "no time of day chosen";
  if (left === undefined) return "not counted";
  if (left <= 0) return "none left";
  const days = Math.floor(left / perDay(medicine));
  if (days === 0) return "less than a day";
  return days === 1 ? "1 more day" : `${days} more days`;
}

/** Such as "9 left, 4 more days". */
export function supply(medicine: Medicine): string {
  return medicine.left === undefined
    ? lasts(medicine)
    : `${medicine.left} left, ${lasts(medicine)}`;
}

/** How many of the doses of today are taken. */
export function progress(taken: number, planned: number): string {
  if (planned === 0) return "Nothing is planned for today";
  if (taken === planned) return "All taken for today";
  return `${taken} of ${planned} taken`;
}

/** Such as "2 × 150 mg". */
export function amount(medicine: Medicine): string {
  return medicine.strength === ""
    ? `${medicine.each} each time`
    : `${medicine.each} × ${medicine.strength}`;
}
