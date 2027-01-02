/** The day and the time of day at the place where somebody lives. */

export type TimeOfDay = "Morning" | "Noon" | "Evening" | "Bedtime";

/** Somebody who goes to bed after midnight still takes the pill of that day. */
const DAY_BEGINS = 4;

export interface Clock {
  /** The day, counted from January 1, 1970, as `utcDay` counts it. */
  day: number;
  time: TimeOfDay;
}

function timeOfDay(hour: number): TimeOfDay {
  if (hour < DAY_BEGINS || hour >= 21) return "Bedtime";
  if (hour < 11) return "Morning";
  return hour < 16 ? "Noon" : "Evening";
}

/**
 * What a clock in this time zone shows, for a time in seconds since 1970.
 * A zone that does not exist fails here.
 *
 * Before four, it is still the day before. Taking four hours off the time would
 * be wrong on the two days a year on which the clocks change, because such a
 * night has an hour more or less. So this asks the clock for its hour.
 */
export function clockIn(zone: string, seconds: number): Clock {
  const local = Temporal.Instant.fromEpochMilliseconds(seconds * 1000)
    .toZonedDateTimeISO(zone);
  const hour = local.hour;
  const date = new Temporal.PlainDate(1970, 1, 1).until(local.toPlainDate());
  return {
    day: hour < DAY_BEGINS ? date.days - 1 : date.days,
    time: timeOfDay(hour),
  };
}

/** Such as "Saturday, January 2". */
export function inWords(day: number): string {
  const date = new Temporal.PlainDate(1970, 1, 1).add({ days: day });
  const weekdays = "Monday Tuesday Wednesday Thursday Friday Saturday Sunday";
  const months =
    "January February March April May June July August September October November December";
  const weekday = weekdays.split(" ")[date.dayOfWeek - 1] ?? "";
  const month = months.split(" ")[date.month - 1] ?? "";
  return `${weekday}, ${month} ${date.day}`;
}
