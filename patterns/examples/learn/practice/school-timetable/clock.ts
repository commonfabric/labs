/** Days and times on a clock in the town of the school. */

export type Clock = {
  /** The day, counted from January 1, 1970, as `utcDay` counts it. */
  day: number;

  /** Such as "08:05". Times in this form have the same order as their texts. */
  time: string;
};

/**
 * What a clock in this time zone shows, for a time in seconds since 1970. A
 * zone that does not exist fails here.
 *
 * It counts in steps of five minutes, because the page does too. So the page
 * and a handler always agree on whether school has begun.
 */
export function clockIn(zone: string, seconds: number): Clock {
  const step = Math.floor(seconds / 300) * 300;
  const local = Temporal.Instant.fromEpochMilliseconds(step * 1000)
    .toZonedDateTimeISO(zone);
  const day = new Temporal.PlainDate(1970, 1, 1).until(local.toPlainDate());
  return {
    day: day.days,
    time: textOf(local.hour * 60 + local.minute),
  };
}

/** Such as "In New York it is Tuesday, about 10:20". */
export function clockText(zone: string, clock: Clock): string {
  // A zone has the name of a town in it, such as "America/New_York".
  const town = zone.slice(zone.lastIndexOf("/") + 1).replaceAll("_", " ");
  return `In ${town} it is ${weekdayName(clock.day)}, about ${clock.time}`;
}

/** Minutes after midnight as a text, such as 485 as "08:05". */
export function textOf(minutes: number): string {
  const hour = `${Math.floor(minutes / 60)}`.padStart(2, "0");
  return `${hour}:${`${minutes % 60}`.padStart(2, "0")}`;
}

/** The other way around. */
export function minutesOf(time: string): number {
  return Number(time.slice(0, 2)) * 60 + Number(time.slice(3, 5));
}

/** From 0 for Monday to 6 for Sunday. Day 0 was a Thursday. */
export function weekdayOf(day: number): number {
  return (day + 3) % 7;
}

/** The Monday of the week that the page shows. At a weekend it is the next one. */
export function schoolWeek(day: number): number {
  const monday = day - weekdayOf(day);
  return weekdayOf(day) < 5 ? monday : monday + 7;
}

export function weekdayName(day: number): string {
  const names = "Monday Tuesday Wednesday Thursday Friday Saturday Sunday";
  return names.split(" ")[weekdayOf(day)] ?? "";
}

/** Such as "January 2". */
export function dateName(day: number): string {
  const months =
    "January February March April May June July August September October November December";
  const date = new Temporal.PlainDate(1970, 1, 1).add({ days: day });
  return `${months.split(" ")[date.month - 1] ?? ""} ${date.day}`;
}

/** Such as "January 4 to 8" or "March 29 to April 2". */
export function weekName(monday: number): string {
  const friday = monday + 4;
  return dateNumber(friday) > 4
    ? `${dateName(monday)} to ${dateNumber(friday)}`
    : `${dateName(monday)} to ${dateName(friday)}`;
}

/** The number of the day in its month. */
export function dateNumber(day: number): number {
  return new Temporal.PlainDate(1970, 1, 1).add({ days: day }).day;
}

/** Such as "tomorrow, Tuesday" or "Monday, January 11". */
export function dayName(day: number, today: number): string {
  if (day === today) return `today, ${weekdayName(day)}`;
  if (day === today + 1) return `tomorrow, ${weekdayName(day)}`;
  return `${weekdayName(day)}, ${dateName(day)}`;
}
