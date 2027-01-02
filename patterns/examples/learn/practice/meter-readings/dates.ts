/** Days as numbers and as words. */

/** The runtime counts days from the start of 1970. This makes one a date. */
export function dateOf(day: number): Temporal.PlainDate {
  return new Temporal.PlainDate(1970, 1, 1).add({ days: day });
}

/** The opposite of `dateOf`. */
export function dayNumber(date: Temporal.PlainDate): number {
  return new Temporal.PlainDate(1970, 1, 1).until(date).days;
}

/** Such as "Jun" for 6. */
export function monthName(month: number): string {
  const names = "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec".split(" ");
  return names[month - 1] ?? "";
}

/** Such as "Jun 24, 2027". */
export function shortDate(day: number): string {
  const date = dateOf(day);
  return `${monthName(date.month)} ${date.day}, ${date.year}`;
}

/** Such as "12 days ago". */
export function ago(day: number, today: number): string {
  const days = today - day;
  if (days <= 0) return "today";
  return days === 1 ? "yesterday" : `${days} days ago`;
}
