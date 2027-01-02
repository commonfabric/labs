/**
 * Days, months and their names. The pattern stores a day as the number of days
 * since the start of 1970, which is how `utcDay` counts them.
 */

export function dateOf(day: number): Temporal.PlainDate {
  return new Temporal.PlainDate(1970, 1, 1).add({ days: day });
}

/** Months are counted too, so that December and January are neighbors. */
export function monthOf(day: number): number {
  const date = dateOf(day);
  return date.year * 12 + date.month - 1;
}

/** The first day of a month that `monthOf` has counted. */
export function firstDay(month: number): number {
  const first = new Temporal.PlainDate(
    Math.floor(month / 12),
    month % 12 + 1,
    1,
  );
  return new Temporal.PlainDate(1970, 1, 1).until(first).days;
}

export function monthName(month: number): string {
  const names =
    "January February March April May June July August September October November December"
      .split(" ");
  return names[month % 12] ?? "";
}

export function weekdayName(day: number): string {
  const names = "Monday Tuesday Wednesday Thursday Friday Saturday Sunday"
    .split(" ");
  return names[dateOf(day).dayOfWeek - 1] ?? "";
}

/** Such as "Friday, January 15". */
export function inWords(day: number): string {
  return `${weekdayName(day)}, ${monthName(monthOf(day))} ${dateOf(day).day}`;
}

/**
 * An evening stays open for one day longer. `utcDay` is the day in UTC, and on
 * an evening in America the next day has begun there.
 */
export function isOver(day: number, utcDay: number): boolean {
  return day < utcDay - 1;
}

/** The next Friday after today, for the example. */
export function nextFriday(utcDay: number): number {
  return utcDay + 1 + (11 - dateOf(utcDay).dayOfWeek) % 7;
}
