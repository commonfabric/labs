/** Days, times and meals at the place where the cat lives. */

/** Dinner after midnight still belongs to the evening before. */
const DAY_BEGINS = 4;

/** What a clock in this time zone shows, for a time in seconds since 1970. */
export function clockIn(
  zone: string,
  seconds: number,
): Temporal.ZonedDateTime {
  return Temporal.Instant.fromEpochMilliseconds(seconds * 1000)
    .toZonedDateTimeISO(zone);
}

/** The day there, in the form "2027-01-23", which sorts correctly as a text. */
export function dayIn(zone: string, seconds: number): string {
  return clockIn(zone, seconds).toPlainDate().toString();
}

export interface Meal {
  /** Counts all meals since 1970, so a later meal has a higher number. */
  number: number;
  name: string;
}

/** The meal that is given at this time, if the cat gets 1, 2 or 3 a day. */
export function mealAt(zone: string, seconds: number, meals: number): Meal {
  const local = clockIn(zone, seconds);
  const early = local.hour < DAY_BEGINS;
  const date = new Temporal.PlainDate(1970, 1, 1).until(local.toPlainDate());
  const day = early ? date.days - 1 : date.days;
  const place = early ? meals - 1 : placeOf(local.hour, meals);
  return { number: day * meals + place, name: mealName(place, meals) };
}

function placeOf(hour: number, meals: number): number {
  if (meals === 1) return 0;
  if (meals === 2) return hour < 14 ? 0 : 1;
  if (hour < 11) return 0;
  return hour < 16 ? 1 : 2;
}

function mealName(place: number, meals: number): string {
  if (meals === 1) return "the meal of the day";
  if (place === 0) return "breakfast";
  return place === meals - 1 ? "dinner" : "lunch";
}

/** For the sheet, such as "2 meals a day: breakfast and dinner". */
export function mealsText(meals: number): string {
  if (meals === 1) return "1 meal a day";
  return meals === 2
    ? "2 meals a day: breakfast and dinner"
    : "3 meals a day: breakfast, lunch and dinner";
}

/** Such as "6:05 PM". */
export function timeText(zone: string, seconds: number): string {
  const { hour, minute } = clockIn(zone, seconds);
  const half = hour < 12 ? "AM" : "PM";
  return `${hour % 12 === 0 ? 12 : hour % 12}:${
    `${minute}`.padStart(2, "0")
  } ${half}`;
}

/** Such as "today at 6:05 PM" or "January 2 at 6:05 PM". */
export function whenText(zone: string, seconds: number, now: number): string {
  const day = clockIn(zone, seconds).toPlainDate();
  const ago = day.until(clockIn(zone, now).toPlainDate()).days;
  // `now` is up to a quarter of an hour old, so a meal can seem to be tomorrow.
  const name = ago <= 0
    ? "today"
    : ago === 1
    ? "yesterday"
    : `${monthName(day.month)} ${day.day}`;
  return `${name} at ${timeText(zone, seconds)}`;
}

function monthName(month: number): string {
  const names =
    "January February March April May June July August September October November December";
  return names.split(" ")[month - 1] ?? "";
}

/** Such as "January 23, 2027", for a day in the form "2027-01-23". */
export function dateText(day: string): string {
  const date = Temporal.PlainDate.from(day);
  return `${monthName(date.month)} ${date.day}, ${date.year}`;
}

/** Such as "Jan 23, 2027", for the edge of the curve. */
export function shortDate(day: string): string {
  const date = Temporal.PlainDate.from(day);
  return `${monthName(date.month).slice(0, 3)} ${date.day}, ${date.year}`;
}
