/** Days as numbers and as words. */

/** The runtime counts days from the start of 1970. This makes one a date. */
export function dateOf(day: number): Temporal.PlainDate {
  return new Temporal.PlainDate(1970, 1, 1).add({ days: day });
}

/** The opposite of `dateOf`. */
export function dayNumber(date: Temporal.PlainDate): number {
  return new Temporal.PlainDate(1970, 1, 1).until(date).days;
}

/** Such as "June 24, 2027". */
export function longDate(day: number): string {
  const names =
    "January February March April May June July August September October November December"
      .split(" ");
  const date = dateOf(day);
  return `${names[date.month - 1] ?? ""} ${date.day}, ${date.year}`;
}

/** Such as "Jun 24, 2027". */
export function shortDate(day: number): string {
  const text = longDate(day);
  return `${text.slice(0, 3)}${text.slice(text.indexOf(" "))}`;
}
