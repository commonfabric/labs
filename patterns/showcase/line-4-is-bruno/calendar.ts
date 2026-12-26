/** Dates as `YYYY-MM-DD` text, and the arithmetic the map needs on them. */

/** The Julian day number: a count that rises by one each day. */
function dayAt(year: number, month: number, day: number): number {
  // Count years from March, so that a leap day comes last.
  const winter = Math.floor((14 - month) / 12);
  const y = year + 4800 - winter;
  const m = month + 12 * winter - 3;
  return day + Math.floor((153 * m + 2) / 5) + 365 * y + Math.floor(y / 4) -
    Math.floor(y / 100) + Math.floor(y / 400) - 32045;
}

export function yearOf(date: string): number {
  return Number(date.slice(0, 4));
}

/** The month of a date. January is 1. */
export function monthOf(date: string): number {
  return Number(date.slice(5, 7));
}

/** How many days of its year have passed when `date` begins. */
export function daysBefore(date: string): number {
  return dayNumber(date) - dayAt(yearOf(date), 1, 1);
}

/** How many days the month has that starts on `date`. */
export function daysInMonth(date: string): number {
  return dayAt(yearOf(date), monthOf(date) + 1, 1) - dayNumber(date);
}

/** A count that rises by one each day. */
export function dayNumber(date: string): number {
  return dayAt(yearOf(date), monthOf(date), Number(date.slice(8, 10)));
}

/** The date `day` stands for, the inverse of `dayNumber()`. */
export function dateOf(day: number): string {
  const centuries = Math.floor((4 * day + 274277) / 146097);
  const shifted = 4 * (day + 1363 + Math.floor(centuries * 3 / 4)) + 3;
  const rest = 5 * Math.floor(shifted % 1461 / 4) + 2;
  const month = (Math.floor(rest / 153) + 2) % 12 + 1;
  const year = Math.floor(shifted / 1461) - 4716 +
    Math.floor((14 - month) / 12);
  return written(year, month, Math.floor(rest % 153 / 5) + 1);
}

/** Year, month and day as date text. */
export function written(year: number, month: number, day: number): string {
  return `${String(year).padStart(4, "0")}-${String(month).padStart(2, "0")}-${
    String(day).padStart(2, "0")
  }`;
}

/** Whether `date` names a day that exists. */
export function isDate(date: string): boolean {
  return /^\d{4}-\d{2}-\d{2}$/.test(date) && dateOf(dayNumber(date)) === date;
}

/** `days` after `date`, or before it when negative. */
export function shifted(date: string, days: number): string {
  return dateOf(dayNumber(date) + days);
}

/** `Mar 14`. */
export function short(date: string): string {
  const month = monthOf(date);
  return `${
    "JanFebMarAprMayJunJulAugSepOctNovDec".slice(month * 3 - 3, month * 3)
  } ${Number(date.slice(8, 10))}`;
}

const MONTHS =
  "January  February March    April    May      June     July     August   SeptemberOctober  November December ";

/** The name of a month. January is 1. */
export function monthName(month: number): string {
  return MONTHS.slice(month * 9 - 9, month * 9).trim();
}

const WEEKDAYS =
  "Monday   Tuesday  WednesdayThursday Friday   Saturday Sunday   ";

/** `Saturday, March 14, 2026`. */
export function long(date: string): string {
  const weekday = dayNumber(date) % 7;
  return `${WEEKDAYS.slice(weekday * 9, weekday * 9 + 9).trim()}, ${
    monthName(monthOf(date))
  } ${Number(date.slice(8, 10))}, ${date.slice(0, 4)}`;
}
