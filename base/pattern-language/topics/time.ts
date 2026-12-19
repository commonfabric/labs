/** UTC captions for the host's integer Unix seconds. */

/** Formats a clock field from 00 through 59. */
function pair(value: number): string {
  return String(value).padStart(2, "0");
}

/** Formats the month, day and minute in the same zone for every viewer. */
export function when(time: number): string {
  // Count March-based years so leap day falls at the end of the year.
  // Day zero of the Unix epoch is day 719468 from March 1 of year zero.
  const days = Math.floor(time / 86400);
  const seconds = time - days * 86400;
  const day = ((days + 719468) % 146097 + 146097) % 146097;
  const adjusted = day - Math.floor(day / 1460) + Math.floor(day / 36524) -
    Math.floor(day / 146096);
  const year = Math.floor(adjusted / 365);
  const ordinal = day - 365 * year - Math.floor(year / 4) +
    Math.floor(year / 100);
  const month = Math.floor((5 * ordinal + 2) / 153);
  const number = ordinal - Math.floor((153 * month + 2) / 5) + 1;
  const months = "MarAprMayJunJulAugSepOctNovDecJanFeb";
  return months.slice(month * 3, month * 3 + 3) + " " + pair(number) + ", " +
    pair(Math.floor(seconds / 3600)) + ":" +
    pair(Math.floor(seconds / 60) % 60) + " UTC";
}
