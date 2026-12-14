/**
 * Supplies pure date operations for the compiler's bootstrap profile.
 * Both directions count days from March 1 of year zero, placing leap days
 * at the end of each year in the Gregorian 400-year cycle.
 */

/** Formats an ECMAScript time value in UTC, including expanded years. */
export function toISOString(value: number): string {
  if (!(Math.abs(value) <= 8640000000000000)) {
    throw new Error("Invalid time value");
  }
  const ms = Math.trunc(value);
  const days = Math.floor(ms / 86400000);
  const time = ms - days * 86400000;
  const z = days + 719468;
  const era = Math.floor(z / 146097);
  const d = z - era * 146097;
  const y = Math.floor(
    (d - Math.floor(d / 1460) + Math.floor(d / 36524) -
      Math.floor(d / 146096)) / 365,
  );
  const ordinal = d - (365 * y + Math.floor(y / 4) - Math.floor(y / 100));
  const m = Math.floor((5 * ordinal + 2) / 153);
  const day = ordinal - Math.floor((153 * m + 2) / 5) + 1;
  const month = m < 10 ? m + 3 : m - 9;
  const year = era * 400 + y + (month <= 2 ? 1 : 0);
  const yyyy = year >= 0 && year <= 9999
    ? String(year).padStart(4, "0")
    : year < 0
    ? "-" + String(-year).padStart(6, "0")
    : "+" + String(year).padStart(6, "0");
  const date = yyyy + "-" + String(month).padStart(2, "0") + "-" +
    String(day).padStart(2, "0");
  const hours = String(Math.floor(time / 3600000)).padStart(2, "0");
  const minutes = String(Math.floor(time / 60000) % 60).padStart(2, "0");
  const seconds = String(Math.floor(time / 1000) % 60).padStart(2, "0");
  const fraction = String(time % 1000).padStart(3, "0");
  return date + "T" + hours + ":" + minutes + ":" + seconds + "." + fraction +
    "Z";
}

/** Parses an ISO timestamp with an explicit UTC designator or numeric offset. */
export function parse(iso: string): number {
  const valid =
    /^([0-9]{4}|[+-][0-9]{6})-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])[Tt]([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9](\.[0-9]+)?([Zz]|[+-]([01][0-9]|2[0-3]):[0-5][0-9])$/
      .test(iso);
  if (!valid || iso.startsWith("-000000")) return 0 / 0;
  const end = iso.startsWith("-") || iso.startsWith("+") ? 7 : 4;
  const year = Number(iso.slice(0, end));
  const rest = iso.slice(end + 1);
  const month = Number(rest.slice(0, 2));
  const day = Number(rest.slice(3, 5));
  const leap = year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0);
  const short = month === 4 || month === 6 || month === 9 || month === 11;
  if (day > (month === 2 ? (leap ? 29 : 28) : (short ? 30 : 31))) return 0 / 0;
  const y = month <= 2 ? year - 1 : year;
  const m = month <= 2 ? month + 9 : month - 3;
  const days = 365 * y + Math.floor(y / 4) - Math.floor(y / 100) +
    Math.floor(y / 400) +
    Math.floor((153 * m + 2) / 5) + day - 1 - 719468;
  const utc = rest.endsWith("Z") || rest.endsWith("z");
  const zone = rest.slice(-6);
  const offset = utc ? 0 : (zone.startsWith("-") ? -1 : 1) *
    (Number(zone.slice(1, 3)) * 60 + Number(zone.slice(4)));
  const minutes = Number(rest.slice(6, 8)) * 60 + Number(rest.slice(9, 11)) -
    offset;
  const seconds = Number(rest.slice(12, 14));
  const fraction = rest.slice(15, utc ? -1 : -6);
  const ms = Number((fraction + "000").slice(0, 3));
  const value = ((days * 1440 + minutes) * 60 + seconds) * 1000 + ms;
  return Math.abs(value) <= 8640000000000000 ? value : 0 / 0;
}
