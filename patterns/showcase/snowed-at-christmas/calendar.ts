/**
 * The station's weeks. A winter runs from July to June, so that Christmas is in
 * the middle. Its weeks start on the same dates every year: the first on
 * July 1, the last on June 23. The last week has eight days. In a leap year the
 * week from February 24 to March 2 has eight days too.
 */

/** The first winter in the book. */
export const FIRST = 1961;

/** Weeks in a winter. */
export const WEEKS = 52;

/** The week from December 23 to 29. */
export const CHRISTMAS = 25;

/** The first and the last week from December through February. */
export const WINTER_STARTS = 22;
export const WINTER_ENDS = 34;

/** The months, in twelve pieces of nine letters. */
const MONTHS =
  "January  February March    April    May      June     July     August   SeptemberOctober  November December ";

/** Weeks in the book before the given week. */
export function place(start: number, week: number): number {
  return (start - FIRST) * WEEKS + week;
}

/** Days from March 1 to the first of a month, for months counted from March. */
function sinceMarch(months: number): number {
  return Math.floor((153 * months + 2) / 5);
}

/** Days from July 1 to the first of a month. */
function monthStart(month: number): number {
  return (sinceMarch((month + 9) % 12) + 243) % 365;
}

/** The month, from 1 to 12, in which the given day after July 1 falls. */
function monthOf(day: number): number {
  const months = Math.floor((5 * ((day + 122) % 365) + 2) / 153);
  return months < 10 ? months + 3 : months - 9;
}

/** The name of a month. */
function monthName(month: number): string {
  return MONTHS.slice(month * 9 - 9, month * 9).trim();
}

/** The calendar year of the given day after July 1. */
function yearOf(start: number, day: number): number {
  return day >= monthStart(1) ? start + 1 : start;
}

/** A date without its year, such as "December 23". */
function dayName(day: number): string {
  const month = monthOf(day);
  return `${monthName(month)} ${day - monthStart(month) + 1}`;
}

/** The days of a week, such as "December 23 to 29, 1978". */
export function weekName(start: number, week: number): string {
  const first = week * 7;
  const last = week === WEEKS - 1 ? 364 : first + 6;
  const year = yearOf(start, first);
  if (year !== yearOf(start, last)) {
    return `${dayName(first)}, ${year} to ${dayName(last)}, ${year + 1}`;
  }
  const end = monthOf(first) === monthOf(last)
    ? `${last - monthStart(monthOf(last)) + 1}`
    : dayName(last);
  return `${dayName(first)} to ${end}, ${year}`;
}

/** The first day of a week without the year, such as "Dec 23". */
export function shortDay(week: number): string {
  const month = monthOf(week * 7);
  return `${monthName(month).slice(0, 3)} ${week * 7 - monthStart(month) + 1}`;
}

/** The calendar year in which a week starts. */
export function weekYear(start: number, week: number): number {
  return yearOf(start, week * 7);
}

/** A winter's name, such as "1978/79". */
export function winterName(start: number): string {
  return `${start}/${`${start + 1}`.slice(2)}`;
}

/**
 * The place in the book of the week that starts on a date, or -1 when no week
 * starts on it.
 */
export function placeOfDate(year: number, month: number, day: number): number {
  if (!Number.isInteger(year) || month < 1 || month > 12 || day < 1) return -1;
  const after = monthStart(month) + day - 1;
  if (after % 7 !== 0 || after >= WEEKS * 7) return -1;
  if (day > 28 && monthOf(after) !== month) return -1;
  const at = place(month >= 7 ? year : year - 1, after / 7);
  return at < 0 ? -1 : at;
}

/** The place in the book of the week that holds a date such as "1978-12-24". */
export function placeOfDay(day: string): number {
  const year = Number(day.slice(0, 4));
  const month = Number(day.slice(5, 7));
  if (month < 1 || month > 12) return -1;
  const after = monthStart(month) + Number(day.slice(8, 10)) - 1;
  return place(
    month >= 7 ? year : year - 1,
    Math.min(WEEKS - 1, Math.floor(after / 7)),
  );
}

/** The first day of a week, such as "1978-12-23". */
export function isoDay(start: number, week: number): string {
  const month = monthOf(week * 7);
  const day = week * 7 - monthStart(month) + 1;
  return `${yearOf(start, week * 7)}-${`${month}`.padStart(2, "0")}-${
    `${day}`.padStart(2, "0")
  }`;
}
