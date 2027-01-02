/** Finds the next birthday, and writes dates in words. */

/** The runtime counts days from the start of 1970. This makes one a date. */
export function dateOf(utcDay: number): Temporal.PlainDate {
  return new Temporal.PlainDate(1970, 1, 1).add({ days: utcDay });
}

/**
 * The day on which a birthday is celebrated in a year. `daysInMonth` knows the
 * leap years, so February 29 becomes February 28 in the other years.
 */
function birthdayIn(year: number, month: number, day: number) {
  const length = new Temporal.PlainDate(year, month, 1).daysInMonth;
  return new Temporal.PlainDate(year, month, Math.min(day, length));
}

/** The birthday of this year, or of next year if this one is over. */
export function nextBirthday(
  born: { month: number; day: number; year?: number },
  today: Temporal.PlainDate,
): Temporal.PlainDate {
  const thisYear = birthdayIn(today.year, born.month, born.day);
  const over = Temporal.PlainDate.compare(thisYear, today) < 0;
  const year = over ? today.year + 1 : today.year;
  // The day of birth itself is no birthday. The first one is a year later.
  const first = born.year === undefined ? year : born.year + 1;
  return birthdayIn(Math.max(year, first), born.month, born.day);
}

export function monthName(month: number): string {
  const names = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
  ];
  return names[month - 1] ?? "";
}

export function weekdayName(date: Temporal.PlainDate): string {
  const names = ["Mon", "Tues", "Wednes", "Thurs", "Fri", "Satur", "Sun"];
  // `dayOfWeek` is 1 for Monday and 7 for Sunday.
  return `${names[date.dayOfWeek - 1] ?? ""}day`;
}

/** Such as "Saturday, January 23". A page cannot show a date object itself. */
export function inWords(date: Temporal.PlainDate): string {
  return `${weekdayName(date)}, ${monthName(date.month)} ${date.day}`;
}
