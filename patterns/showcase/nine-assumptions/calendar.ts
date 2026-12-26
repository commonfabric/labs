/** Days are counted from 1 January 1970, as `utcDay` counts them. */

const MONTHS =
  "January February March April May June July August September October November December";

type Day = { year: number; month: number; day: number };

/** Turns a count of days into a date. */
function dateOf(count: number): Day {
  const z = count + 719468;
  const era = Math.floor(z / 146097);
  const doe = z - era * 146097;
  const yoe = Math.floor(
    (doe - Math.floor(doe / 1460) + Math.floor(doe / 36524) -
      Math.floor(doe / 146096)) / 365,
  );
  const doy = doe - (365 * yoe + Math.floor(yoe / 4) - Math.floor(yoe / 100));
  const mp = Math.floor((5 * doy + 2) / 153);
  const month = mp < 10 ? mp + 3 : mp - 9;
  return {
    year: yoe + era * 400 + (month <= 2 ? 1 : 0),
    month,
    day: doy - Math.floor((153 * mp + 2) / 5) + 1,
  };
}

/** Turns a date such as "2026-12-21" into a count of days, or 0. */
export function countOf(text: string): number {
  const parts = text.trim().split("-");
  const y = Number(parts.at(0) ?? "");
  const month = Number(parts.at(1) ?? "");
  const day = Number(parts.at(2) ?? "");
  if (!(y > 1970 && y < 2200 && month >= 1 && month <= 12 && day >= 1)) {
    return 0;
  }
  if (day > 31) return 0;
  const year = month <= 2 ? y - 1 : y;
  const era = Math.floor(year / 400);
  const yoe = year - era * 400;
  const doy = Math.floor((153 * (month > 2 ? month - 3 : month + 9) + 2) / 5) +
    day - 1;
  const doe = yoe * 365 + Math.floor(yoe / 4) - Math.floor(yoe / 100) + doy;
  const count = era * 146097 + doe - 719468;
  // The 31st of April would be the first of May.
  return day > 28 && dateOf(count).month !== month ? 0 : count;
}

function two(value: number): string {
  return value < 10 ? `0${value}` : `${value}`;
}

/** For example "2026-12-21". */
export function isoDay(count: number): string {
  const date = dateOf(count);
  return `${date.year}-${two(date.month)}-${two(date.day)}`;
}

/** For example "21 December". */
export function dayWords(count: number): string {
  const date = dateOf(count);
  return `${date.day} ${MONTHS.split(" ").at(date.month - 1) ?? ""}`;
}

/** For example "14 to 20 December" or "30 November to 6 December". */
export function weekWords(opened: number, week: number): string {
  const first = dateOf(opened + (week - 1) * 7);
  const last = dayWords(opened + (week - 1) * 7 + 6);
  return first.month === dateOf(opened + (week - 1) * 7 + 6).month
    ? `${first.day} to ${last}`
    : `${dayWords(opened + (week - 1) * 7)} to ${last}`;
}
