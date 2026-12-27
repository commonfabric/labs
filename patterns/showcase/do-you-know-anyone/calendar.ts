/** Dates from the number of days since the first of January 1970. */

const MONTHS =
  "January February March April May June July August September October November December"
    .split(" ");

/** The year, month (from 1) and day of the month of a day. */
export function dateOf(
  day: number,
): { year: number; month: number; day: number } {
  const z = day + 719468;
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

export function yearOf(day: number): number {
  return dateOf(day).year;
}

/** Such as "December 2026". */
export function monthOf(day: number): string {
  const { year, month } = dateOf(day);
  return `${MONTHS.at(month - 1) ?? ""} ${year}`;
}

/** How long ago a day was, such as "yesterday". */
export function ago(day: number, today: number): string {
  const days = today - day;
  if (days <= 0) return "today";
  if (days === 1) return "yesterday";
  return days < 14 ? `${days} days ago` : `${Math.floor(days / 7)} weeks ago`;
}
