/** Days as the journal writes them. */

/** A day such as "2026-12-24", from the days since 1970 that a page gets. */
export function dayFrom(utcDay: number): string {
  return new Temporal.PlainDate(1970, 1, 1).add({ days: utcDay }).toString();
}

export function weekday(day: string): string {
  const names = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
  ];
  return names[Temporal.PlainDate.from(day).dayOfWeek - 1] ?? "";
}

/** Such as "Dec 2026". */
export function month(day: string): string {
  const names = [
    "Jan",
    "Feb",
    "Mar",
    "Apr",
    "May",
    "Jun",
    "Jul",
    "Aug",
    "Sep",
    "Oct",
    "Nov",
    "Dec",
  ];
  const date = Temporal.PlainDate.from(day);
  return `${names[date.month - 1] ?? ""} ${date.year}`;
}

export function dayOfMonth(day: string): number {
  return Temporal.PlainDate.from(day).day;
}
