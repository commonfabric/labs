/** Reads and writes days, times of day and durations. */

/** The runtime counts days from the start of 1970. This makes one a date. */
export function dateOf(utcDay: number): Temporal.PlainDate {
  return new Temporal.PlainDate(1970, 1, 1).add({ days: utcDay });
}

/**
 * Reads a text such as "06:45" as minutes from midnight. A text that is no time
 * of day, such as "98:00", gives `NaN`, because no clock shows it.
 */
export function minutesOf(time: string): number {
  const minutes = Number(time.slice(0, 2)) * 60 + Number(time.slice(3, 5));
  return timeOf(minutes) === time ? minutes : NaN;
}

/** The opposite of `minutesOf`. It gives "22:45" for 1365 and also for -75. */
export function timeOf(minutes: number): string {
  const rounded = (Math.round(minutes) + 1440) % 1440;
  const hour = `${Math.floor(rounded / 60)}`.padStart(2, "0");
  const minute = `${rounded % 60}`.padStart(2, "0");
  return `${hour}:${minute}`;
}

/** Such as "10:45 PM". */
export function clock(minutes: number): string {
  const time = timeOf(minutes);
  const hour = Number(time.slice(0, 2));
  const half = hour < 12 ? "AM" : "PM";
  return `${hour % 12 === 0 ? 12 : hour % 12}${time.slice(2)} ${half}`;
}

/**
 * Such as "7 h 20 min". This is the difference between two clocks. In the two
 * nights a year in which the clocks change, a person sleeps an hour more or less.
 */
export function duration(minutes: number): string {
  const rounded = Math.round(minutes);
  return `${Math.floor(rounded / 60)} h ${rounded % 60} min`;
}
