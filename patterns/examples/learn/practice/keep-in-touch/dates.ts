/** Dates from numbers and texts, and in words. */

/** The runtime counts days from the start of 1970. This makes one a date. */
export function dayNumber(utcDay: number): Temporal.PlainDate {
  return new Temporal.PlainDate(1970, 1, 1).add({ days: utcDay });
}

export function dateOf(day: string): Temporal.PlainDate {
  return Temporal.PlainDate.from(day);
}

/** Such as "December 20". Another year than the present one is added. */
export function inWords(
  date: Temporal.PlainDate,
  today: Temporal.PlainDate,
): string {
  const months =
    "January February March April May June July August September October November December";
  const month = months.split(" ")[date.month - 1] ?? "";
  return date.year === today.year
    ? `${month} ${date.day}`
    : `${month} ${date.day}, ${date.year}`;
}
