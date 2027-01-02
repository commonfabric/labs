/** The nights that a person keeps, and dates in words. */

export interface Night {
  name: string;

  /** The day on which the night begins, such as "2027-07-17". */
  date: string;
}

export type StartingNights = [
  { name: "The first people on the moon"; date: "1969-07-20" },
  { name: "Mila was born"; date: "2019-03-20" },
  { name: "Camping by the lake"; date: "2027-07-17" },
  { name: "Total eclipse of the moon"; date: "2028-12-31" },
];

/** The runtime counts days from the start of 1970. This makes one a date. */
export function dateOf(day: number): Temporal.PlainDate {
  return new Temporal.PlainDate(1970, 1, 1).add({ days: day });
}

/** The opposite of `dateOf`. */
export function dayNumber(date: Temporal.PlainDate): number {
  return new Temporal.PlainDate(1970, 1, 1).until(date).days;
}

export function monthName(month: number): string {
  const names =
    "January February March April May June July August September October November December"
      .split(" ");
  return names[month - 1] ?? "";
}

/** Such as "Friday, January 22". */
export function inWords(date: Temporal.PlainDate): string {
  const names = "Monday Tuesday Wednesday Thursday Friday Saturday Sunday"
    .split(" ");
  const weekday = names[date.dayOfWeek - 1] ?? "";
  return `${weekday}, ${monthName(date.month)} ${date.day}`;
}

export function countdown(days: number): string {
  if (days === 0) return "today";
  if (days === 1) return "tomorrow";
  return `in ${days} days`;
}
