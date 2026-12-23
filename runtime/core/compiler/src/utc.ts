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

/**
 * Parses the forms of ISO 8601 that ECMAScript defines, with RFC 3339's space
 * between date and time and offsets without a colon, and the dates of mail
 * (RFC 5322). Returns not-a-number for any other text, for a day that the month
 * does not have, and for a time without an offset, which has no meaning here.
 */
export function parse(text: string): number {
  // A text that matches never equals its replacement.
  const iso = text.replace(
    /^([0-9]{4}|[+-][0-9]{6})(?:-([0-9]{2})(?:-([0-9]{2}))?)?(?:[Tt ]([0-9]{2}):([0-9]{2})(?::([0-9]{2})(?:\.([0-9]+))?)?([Zz]|[+-][0-9]{2}:?[0-9]{2}))?$/,
    ",$1,$2,$3,$4,$5,$6,$7,$8",
  );
  if (iso !== text) {
    const parts = iso.split(",");
    const year = part(parts, 1);
    if (year === "-000000") return 0 / 0;
    return instant(
      Number(year),
      Number(part(parts, 2) || "1"),
      Number(part(parts, 3) || "1"),
      Number(part(parts, 4)),
      Number(part(parts, 5)),
      Number(part(parts, 6)),
      Number((part(parts, 7) + "000").slice(0, 3)),
      part(parts, 8) || "Z",
    );
  }
  const mail = text.replace(
    /^\s*(?:[a-z]{3,9},?\s*)?([0-9]{1,2})\s+([a-z]{3})\s+([0-9]{4,6}|[0-9]{2})\s+([0-9]{2}):([0-9]{2})(?::([0-9]{2}))?\s+([+-][0-9]{4}|[a-z]{1,3})\s*(?:\([^()]*\)\s*)?$/i,
    ",$1,$2,$3,$4,$5,$6,$7",
  );
  if (mail === text) return 0 / 0;
  const parts = mail.split(",");
  const month = "janfebmaraprmayjunjulaugsepoctnovdec".indexOf(
    part(parts, 2).toLowerCase(),
  );
  if (month % 3 !== 0) return 0 / 0;
  const digits = part(parts, 3);
  const year = Number(digits);
  return instant(
    digits.length > 2 ? year : year < 50 ? 2000 + year : 1900 + year,
    month / 3 + 1,
    Number(part(parts, 1)),
    Number(part(parts, 4)),
    Number(part(parts, 5)),
    Number(part(parts, 6)),
    0,
    part(parts, 7),
  );
}

function part(parts: string[], index: number): string {
  return parts.at(index) ?? "";
}

function instant(
  year: number,
  month: number,
  day: number,
  hour: number,
  minute: number,
  second: number,
  ms: number,
  zone: string,
): number {
  const leap = year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0);
  const short = month === 4 || month === 6 || month === 9 || month === 11;
  const last = month === 2 ? (leap ? 29 : 28) : short ? 30 : 31;
  const midnight = hour === 24 && minute === 0 && second === 0 && ms === 0;
  if (
    month < 1 || month > 12 || day < 1 || day > last ||
    hour > 23 && !midnight || minute > 59 || second > 59
  ) return 0 / 0;
  const y = month <= 2 ? year - 1 : year;
  const m = month <= 2 ? month + 9 : month - 3;
  const days = 365 * y + Math.floor(y / 4) - Math.floor(y / 100) +
    Math.floor(y / 400) +
    Math.floor((153 * m + 2) / 5) + day - 1 - 719468;
  const minutes = days * 1440 + hour * 60 + minute - offset(zone);
  const value = (minutes * 60 + second) * 1000 + ms;
  return Math.abs(value) <= 8640000000000000 ? value : 0 / 0;
}

/** The minutes ahead of UTC, of which mail names a few by their letters. */
function offset(zone: string): number {
  if (zone.startsWith("+") || zone.startsWith("-")) {
    const hours = Number(zone.slice(1, 3));
    const minutes = Number(zone.slice(-2));
    if (hours > 23 || minutes > 59) return 0 / 0;
    return (zone.startsWith("-") ? -1 : 1) * (hours * 60 + minutes);
  }
  const name = zone.toUpperCase();
  if (name === "Z" || name === "UT" || name === "UTC" || name === "GMT") {
    return 0;
  }
  if (name.length !== 3 || !name.endsWith("T")) return 0 / 0;
  const standard = -300 - 60 * "ECMP".indexOf(name.slice(0, 1));
  if (standard > -300) return 0 / 0;
  if (name.slice(1, 2) === "S") return standard;
  return name.slice(1, 2) === "D" ? standard + 60 : 0 / 0;
}
