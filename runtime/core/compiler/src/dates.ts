/**
 * The date functions behind `Date` and `Temporal`. The compiler links this
 * module when a pattern uses one of them.
 *
 * An instant is a number of milliseconds since the start of 1970 in UTC, a
 * plain date a number of days since then, and a local time the milliseconds
 * that an instant would have if its clock showed UTC. `Temporal` counts
 * nanoseconds. Finer digits of a text are dropped here, as `Date` does.
 *
 * Both directions between days and dates count days from March 1 of year zero,
 * placing leap days at the end of each year in the Gregorian 400-year cycle.
 */

/** Lookups in the time zone table of the operation library. */
declare const TimeZone: {
  /** The name of a zone as the table writes it, or nothing if there is none. */
  name(zone: string): string | undefined;
  /** The seconds by which a zone is ahead of UTC at an instant. */
  offset(zone: string, instant: number): number | undefined;
  /**
   * The instant at which clocks in a zone show a local time. For a time that
   * they skip, `start` gives the end of the gap instead of the time after it.
   */
  instant(zone: string, local: number, start: boolean): number | undefined;
};

type Zoned = { instant: number; zone: string };
type Duration = {
  years?: number;
  months?: number;
  weeks?: number;
  days?: number;
  hours?: number;
  minutes?: number;
  seconds?: number;
  milliseconds?: number;
};
type Read<T> =
  | { status: "fulfilled"; value: T }
  | { status: "rejected"; reason: string };

const NOT_A_DATE = "decode: the text is not a date of the declared type";
const NO_ZONE = "decode: the text names an unknown time zone";
const NO_OFFSET =
  "decode: the time zone does not have the offset of the text at that time";
const DAY = 86400000;
/** The instants of `Date` and `Temporal` lie this near to the start of 1970. */
const LIMIT = 8640000000000000;
/** The days of `Temporal.PlainDate` lie this near to the start of 1970. */
const DAYS = 100000001;

/**
 * Refuses a number that stands for no date, after `day`, `local` or `near` has
 * checked its range. The functions here make none, but an event or a program
 * outside can send one.
 */
function valid(value: number): number {
  if (!Number.isInteger(value)) throw new Error("Invalid date or time");
  return value;
}

/** The date of a day. */
function civil(days: number): { year: number; month: number; day: number } {
  // `day` cannot check it here, because a helper cannot call itself and the
  // argument of `day` comes from here.
  const z = valid(days >= -DAYS && days < DAYS ? days : 0 / 0) + 719468;
  const era = Math.floor(z / 146097);
  const d = z - era * 146097;
  const y = Math.floor(
    (d - Math.floor(d / 1460) + Math.floor(d / 36524) -
      Math.floor(d / 146096)) / 365,
  );
  const ordinal = d - (365 * y + Math.floor(y / 4) - Math.floor(y / 100));
  const m = Math.floor((5 * ordinal + 2) / 153);
  return {
    year: era * 400 + y + (m < 10 ? 0 : 1),
    month: m < 10 ? m + 3 : m - 9,
    day: ordinal - Math.floor((153 * m + 2) / 5) + 1,
  };
}

/** The day of a date, or not-a-number if the month does not have that day. */
function dayOf(year: number, month: number, day: number): number {
  if (!(day >= 1 && day <= lastDay(year, month))) return 0 / 0;
  const y = month <= 2 ? year - 1 : year;
  const m = month <= 2 ? month + 9 : month - 3;
  return 365 * y + Math.floor(y / 4) - Math.floor(y / 100) +
    Math.floor(y / 400) + Math.floor((153 * m + 2) / 5) + day - 1 - 719468;
}

/** The number of days in a month, or zero if there is no such month. */
function lastDay(year: number, month: number): number {
  if (!(month >= 1 && month <= 12)) return 0;
  if (month === 2) {
    const leap = year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0);
    return leap ? 29 : 28;
  }
  return month === 4 || month === 6 || month === 9 || month === 11 ? 30 : 31;
}

/** The milliseconds since midnight, or not-a-number if no clock shows that. */
function clock(
  hour: number,
  minute: number,
  second: number,
  millisecond: number,
): number {
  if (
    !(hour >= 0 && hour <= 23 && minute >= 0 && minute <= 59 && second >= 0 &&
      second <= 59 && millisecond >= 0 && millisecond <= 999)
  ) return 0 / 0;
  return ((hour * 60 + minute) * 60 + second) * 1000 + millisecond;
}

function digits(value: number, length: number): string {
  return String(value).padStart(length, "0");
}

function dateText(days: number): string {
  const { year, month, day } = civil(days);
  const yyyy = year >= 0 && year <= 9999
    ? digits(year, 4)
    : (year < 0 ? "-" : "+") + digits(Math.abs(year), 6);
  return yyyy + "-" + digits(month, 2) + "-" + digits(day, 2);
}

/** The date and time to the second. */
function localText(value: number): string {
  const days = Math.floor(valid(local(value)) / DAY);
  const second = Math.floor((value - days * DAY) / 1000);
  return dateText(days) + "T" + digits(Math.floor(second / 3600), 2) + ":" +
    digits(Math.floor(second / 60) % 60, 2) + ":" + digits(second % 60, 2);
}

/** The digits after the second with their point, without zeros at the end. */
function fractionText(local: number): string {
  const ms = local - Math.floor(local / 1000) * 1000;
  return ms === 0 ? "" : ("." + digits(ms, 3)).replace(/0+$/, "");
}

/** Formats an ECMAScript time value in UTC, including expanded years. */
export function toISOString(value: number): string {
  if (!(Math.abs(value) <= LIMIT)) throw new Error("Invalid time value");
  const ms = Math.trunc(value);
  const fraction = digits(ms - Math.floor(ms / 1000) * 1000, 3);
  return localText(ms) + "." + fraction + "Z";
}

/**
 * No text that is a date is longer than this. Regular expressions cost their
 * length times that of the text, so the parsers take a text apart first and
 * use expressions for short pieces only.
 */
const LONGEST = 200;

/**
 * The number that `least` to `most` digits write, or not-a-number. Only digits
 * come back as they were, which costs less than a regular expression. It holds
 * up to fifteen digits, which a number keeps exactly.
 */
function count(text: string, least: number, most: number): number {
  if (text.length < least || text.length > most) return 0 / 0;
  const value = Number(text);
  return value >= 0 && `${value}`.padStart(text.length, "0") === text
    ? value
    : 0 / 0;
}

/** Not-a-number for an instant that `Date` and `Temporal` do not have. */
function near(instant: number): number {
  return Math.abs(instant) <= LIMIT ? instant : 0 / 0;
}

/** The day at the start of a text, with dashes or without, and what follows. */
function dated(text: string): { days: number; dashed: boolean; rest: string } {
  const minus = text.startsWith("-");
  const signed = minus || text.startsWith("+");
  const digits = signed
    ? count(text.slice(1, 7), 6, 6)
    : count(text.slice(0, 4), 4, 4);
  const after = text.slice(signed ? 7 : 4);
  const dashed = after.startsWith("-") && after.slice(3, 4) === "-";
  // There is no year -000000.
  const days = minus && digits === 0 ? 0 / 0 : dayOf(
    minus ? -digits : digits,
    count(dashed ? after.slice(1, 3) : after.slice(0, 2), 2, 2),
    count(dashed ? after.slice(4, 6) : after.slice(2, 4), 2, 2),
  );
  return { days, dashed, rest: after.slice(dashed ? 6 : 4) };
}

/**
 * The seconds since midnight that two digits each for the hours, minutes and
 * seconds give, with colons or without. The last ones can be absent.
 */
function secondsOf(text: string, leap: boolean): number {
  const colons = text.includes(":");
  const placed = text.slice(2, 3) === ":" &&
    (text.length === 5 || text.length === 8 && text.slice(5, 6) === ":");
  if (colons && !placed) return 0 / 0;
  const plain = colons ? text.split(":").join("") : text;
  if (plain.length % 2 !== 0 || Number.isNaN(count(plain, 2, 6))) return 0 / 0;
  const all = plain.padEnd(6, "0");
  const second = Number(all.slice(4));
  return clock(
    Number(all.slice(0, 2)),
    Number(all.slice(2, 4)),
    // A clock shows a leap second. No instant is one.
    leap && second === 60 ? 59 : second,
    0,
  ) / 1000;
}

/** The seconds ahead of UTC of an offset, such as `+01`, `-0330` or `Z`. */
function offsetOf(text: string): number {
  if (text === "" || text === "Z" || text === "z") return 0;
  const seconds = secondsOf(text.slice(1), false);
  return text.startsWith("-") ? -seconds : seconds;
}

/**
 * The time after a date in ISO 8601, in milliseconds since midnight, and the
 * offset after it as written. Both can be absent.
 */
function timed(
  rest: string,
  digits: number,
): { time: number; offset: string } {
  if (rest === "") return { time: 0, offset: "" };
  const zulu = rest.endsWith("Z") || rest.endsWith("z");
  const sign = Math.max(rest.indexOf("+"), rest.indexOf("-"));
  const end = zulu ? rest.length - 1 : sign < 0 ? rest.length : sign;
  const point = Math.max(rest.indexOf("."), rest.indexOf(","));
  const whole = rest.slice(1, point < 0 ? end : point);
  const fraction = point < 0 ? "0" : rest.slice(point + 1, end);
  const lead = rest.slice(0, 1);
  const known = (lead === "T" || lead === "t" || lead === " ") &&
    (point < 0 || whole.length >= 6) &&
    fraction.length <= digits && /^\d+$/.test(fraction);
  return {
    time: known
      ? secondsOf(whole, true) * 1000 + Number((fraction + "00").slice(0, 3))
      : 0 / 0,
    offset: rest.slice(end),
  };
}

/**
 * Parses the forms of ISO 8601 that ECMAScript defines, with RFC 3339's space
 * between date and time and offsets without a colon, and the dates of mail
 * (RFC 5322). Returns not-a-number for any other text, for a day that the month
 * does not have, and for a time without an offset, which has no meaning here.
 */
export function parse(text: string): number {
  if (text.length > LONGEST) return 0 / 0;
  // A year or a month alone stands for its first day.
  const time = Math.max(
    text.indexOf("T"),
    text.indexOf("t"),
    text.indexOf(" "),
  );
  const day = time < 0 ? text : text.slice(0, time);
  const dashes = day.slice(1).split("-").length - 1;
  const date = dated(
    day + (dashes === 0 ? "-01-01" : dashes === 1 ? "-01" : "") +
      (time < 0 ? "" : text.slice(time)),
  );
  if (Number.isNaN(date.days)) return mail(text, 0 / 0);
  if (!date.dashed) return 0 / 0;
  if (date.rest === "") return near(date.days * DAY);
  const rest = date.rest;
  const midnight = rest.slice(1, 3) === "24";
  const at = timed(
    midnight ? rest.slice(0, 1) + "00" + rest.slice(3) : rest,
    LONGEST,
  );
  if (
    rest.slice(3, 4) !== ":" || rest.slice(6, 9) === ":60" ||
    rest.includes(",") || at.offset === "" || midnight && at.time !== 0 ||
    at.offset.length > 1 && at.offset.replace(/:/g, "").length !== 5
  ) return 0 / 0;
  return near(
    (midnight ? date.days + 1 : date.days) * DAY + at.time -
      offsetOf(at.offset) * 1000,
  );
}

/**
 * Reads the date of a mail message with the obsolete forms of RFC 5322.
 * `unknown` is the offset for a zone whose letters it does not define.
 */
function mail(text: string, unknown: number): number {
  if (text.length > LONGEST) return 0 / 0;
  let plain = text;
  // Comments can hold comments. Mail programs write the name of the zone.
  if (text.includes("(")) {
    let depth = -1;
    plain = "";
    // A backslash takes the meaning from a bracket. It stays in the text,
    // because it is an error outside a comment.
    for (const opened of text.replace(/\\./g, "\\").split("(")) {
      const closed = opened.split(")");
      depth += 2 - closed.length;
      if (depth === 0) plain += " " + (closed.at(-1) ?? "");
      // Nothing in a date contains a bracket, so this text is refused below.
      if (depth < 0) plain += ")";
    }
    if (depth !== 0) return 0 / 0;
  }
  const comma = plain.indexOf(",");
  let line = plain.slice(comma + 1).trim();
  if (line.includes("  ") || line.includes("\t") || line.includes("\n")) {
    line = line.replace(/[ \t\r\n]+/g, " ");
  }
  if (line.includes(" :") || line.includes(": ")) {
    line = line.split(":").map((part) => part.trim()).join(":");
  }
  const words = line.split(" ");
  // The day of the week, with its comma or without, is not checked.
  const start = words.length - 5;
  if (start !== 0 && (start !== 1 || comma >= 0)) return 0 / 0;
  const weekday = comma >= 0
    ? plain.slice(0, comma).trim()
    : start === 1
    ? words.at(0) ?? ""
    : "Mon";
  const month = named(words.at(start + 1) ?? "", MONTHS);
  if (
    named(weekday.slice(0, 3), WEEKDAYS) < 0 ||
    !/^[a-z]{3,9}$/i.test(weekday) || month < 0
  ) return 0 / 0;
  const digits = words.at(start + 2) ?? "";
  const year = count(digits, 2, 6) +
    (digits.length === 2 && Number(digits) < 50
      ? 2000
      : digits.length < 4
      ? 1900
      : 0);
  const times = (words.at(start + 3) ?? "").split(":");
  if (times.length > 3) return 0 / 0;
  const second = count(times.at(2) ?? "00", 2, 2);
  const time = clock(
    count(times.at(0) ?? "", 1, 2),
    count(times.at(1) ?? "", 2, 2),
    second === 60 ? 59 : second,
    0,
  );
  return near(
    dayOf(year, month + 1, count(words.at(start) ?? "", 1, 2)) * DAY + time -
      zoneSeconds(words.at(start + 4) ?? "", unknown) * 1000,
  );
}

const MONTHS = "janfebmaraprmayjunjulaugsepoctnovdec";
const WEEKDAYS = "montuewedthufrisatsun";

/** The place of a name among names of three letters, or a negative number. */
function named(text: string, names: string): number {
  const at = text.length === 3 ? names.indexOf(text.toLowerCase()) : -1;
  return at % 3 === 0 ? at / 3 : -1;
}

/** The seconds ahead of UTC of the zone in the date of a mail. */
function zoneSeconds(zone: string, unknown: number): number {
  if (zone.startsWith("+") || zone.startsWith("-")) {
    return zone.length === 5 && !zone.includes(":") ? offsetOf(zone) : 0 / 0;
  }
  const name = zone.toUpperCase();
  // `AM` and `PM` belong to a clock of twelve hours, which mail does not use.
  if (name === "AM" || name === "PM" || !/^[A-Z]{1,5}$/.test(name)) {
    return 0 / 0;
  }
  return letters(name) ?? unknown;
}

/** The seconds ahead of UTC of a zone that RFC 5322 names by its letters. */
function letters(zone: string): number | undefined {
  if (zone === "Z" || zone === "UT" || zone === "UTC" || zone === "GMT") {
    return 0;
  }
  const standard = ["EST", "CST", "MST", "PST"].indexOf(zone);
  if (standard >= 0) return (-5 - standard) * 3600;
  const summer = ["EDT", "CDT", "MDT", "PDT"].indexOf(zone);
  return summer >= 0 ? (-4 - summer) * 3600 : undefined;
}

/** What an ISO 8601 text with the annotations of RFC 9557 says. */
type Written = {
  local: number;
  timed: boolean;
  /** As written, or empty. */
  offset: string;
  zone: string;
};

function written(text: string): Written | undefined {
  if (text.length > LONGEST) return undefined;
  const start = text.indexOf("[");
  const zone = start < 0 ? "" : zoneOf(text.slice(start));
  const date = dated(start < 0 ? text : text.slice(0, start));
  const at = timed(date.rest, 9);
  const local = date.days * DAY + at.time;
  return Number.isNaN(local + offsetOf(at.offset)) || zone === undefined
    ? undefined
    : { local, timed: date.rest !== "", offset: at.offset, zone };
}

/**
 * The time zone among annotations in brackets, empty if they name none, or
 * nothing if they require what is not supported here, as another calendar.
 */
function zoneOf(annotations: string): string | undefined {
  if (!annotations.endsWith("]")) return undefined;
  let zone = "";
  const items = annotations.slice(1, -1).split("][");
  for (const [index, item] of items.entries()) {
    const critical = item.startsWith("!");
    const body = critical ? item.slice(1) : item;
    if (body.includes("=")) {
      if (!/^[a-z_][a-z0-9_-]*=[A-Za-z0-9]+(?:-[A-Za-z0-9]+)*$/.test(body)) {
        return undefined;
      }
      const calendar = body.startsWith("u-ca=");
      if (calendar ? body.toLowerCase() !== "u-ca=iso8601" : critical) {
        return undefined;
      }
    } else if (
      index === 0 &&
      /^(?:[A-Za-z._][A-Za-z0-9._+/-]*|[+-][0-9]{2}(?::?[0-9]{2})?)$/.test(body)
    ) {
      zone = body;
    } else {
      return undefined;
    }
  }
  return zone;
}

/** Refuses the event or the value, as `Temporal` throws a `RangeError`. */
function found(value: number): number {
  if (Number.isNaN(value)) throw new Error("Invalid date or time");
  return value + 0;
}

function day(days: number): number {
  return days >= -DAYS && days < DAYS ? days : 0 / 0;
}

function local(value: number): number {
  return Math.abs(value) < LIMIT + DAY ? value : 0 / 0;
}

function instantIn(text: string): number {
  const at = written(text);
  if (!at || at.offset === "") return 0 / 0;
  return near(at.local - offsetOf(at.offset) * 1000);
}

function localIn(text: string): number {
  const at = written(text);
  return !at || at.offset.toUpperCase() === "Z" ? 0 / 0 : at.local;
}

function dayIn(text: string): number {
  return day(Math.floor(localIn(text) / DAY));
}

function read(value: number): Read<number> {
  return Number.isNaN(value)
    ? { status: "rejected", reason: NOT_A_DATE }
    : { status: "fulfilled", value: value + 0 };
}

export function Instant_decode(text: string): Read<number> {
  // Only the date of a mail has a space or a comma this early.
  const start = text.slice(0, 4);
  const instant = start.includes(" ") || start.includes(",")
    ? 0 / 0
    : instantIn(text);
  // RFC 5322 reads letters without a known meaning as an offset of zero.
  return read(Number.isNaN(instant) ? mail(text, 0) : instant);
}

export function PlainDate_decode(text: string): Read<number> {
  return read(dayIn(text));
}

export function PlainDateTime_decode(text: string): Read<number> {
  return read(local(localIn(text)));
}

export function ZonedDateTime_decode(text: string): Read<Zoned> {
  const at = written(text);
  if (!at || at.zone === "") {
    return { status: "rejected", reason: NOT_A_DATE };
  }
  const zone = TimeZone.name(at.zone);
  if (zone === undefined) return { status: "rejected", reason: NO_ZONE };
  const stated = offsetOf(at.offset) * 1000;
  let instant = near(at.local - stated);
  if (at.offset === "") {
    instant = TimeZone.instant(zone, at.local, !at.timed) ?? 0 / 0;
  } else if (at.offset.toUpperCase() !== "Z") {
    // An offset without seconds stands for one that rounds to its minute.
    const rounds = at.offset.replace(/:/g, "").length < 7;
    let same = false;
    for (const beside of [0, -DAY, DAY]) {
      const offset =
        (TimeZone.offset(zone, at.local - stated + beside) ?? 0 / 0) * 1000;
      if (
        !same && (offset === stated || rounds && minute(offset) === stated) &&
        TimeZone.offset(zone, at.local - offset) === offset / 1000
      ) {
        same = true;
        instant = near(at.local - offset);
      }
    }
    if (!same && !Number.isNaN(instant)) {
      return { status: "rejected", reason: NO_OFFSET };
    }
  }
  return Number.isNaN(instant)
    ? { status: "rejected", reason: NOT_A_DATE }
    : { status: "fulfilled", value: { instant: instant + 0, zone } };
}

/** The offset to the nearest minute, half a minute away from zero. */
function minute(offset: number): number {
  const minutes = Math.floor(Math.abs(offset) / 60000 + 0.5);
  return (offset < 0 ? -minutes : minutes) * 60000;
}

/** Reads a text, or refuses it as `Temporal` throws a `RangeError`. */
function required<T>(result: Read<T>): T {
  if (result.status === "rejected") throw new Error("Invalid date or time");
  return result.value;
}

/** The milliseconds of the parts of a duration that have a fixed length. */
function elapsed(duration: Duration): number {
  return ((duration.hours ?? 0) * 60 + (duration.minutes ?? 0)) * 60000 +
    (duration.seconds ?? 0) * 1000 + (duration.milliseconds ?? 0);
}

/** Refuses parts that are not whole numbers or that differ in their sign. */
function checked(duration: Duration): Duration {
  const parts = [
    duration.years ?? 0,
    duration.months ?? 0,
    duration.weeks ?? 0,
    duration.days ?? 0,
    duration.hours ?? 0,
    duration.minutes ?? 0,
    duration.seconds ?? 0,
    duration.milliseconds ?? 0,
  ];
  if (
    !parts.every((part) => Number.isInteger(part)) ||
    parts.some((part) => part < 0) && parts.some((part) => part > 0)
  ) throw new Error("Invalid duration");
  return duration;
}

/**
 * Adds the years and months, takes the last day of a month that is too short,
 * and then adds the weeks and days.
 */
function moved(days: number, duration: Duration, sign: number): number {
  const date = civil(days);
  const months = date.year * 12 + date.month - 1 +
    sign * ((duration.years ?? 0) * 12 + (duration.months ?? 0));
  const year = Math.floor(months / 12);
  const month = months - year * 12 + 1;
  return dayOf(year, month, Math.min(date.day, lastDay(year, month))) +
    sign * ((duration.weeks ?? 0) * 7 + (duration.days ?? 0));
}

function movedLocal(value: number, duration: Duration, sign: number): number {
  const days = Math.floor(value / DAY);
  return moved(days, duration, sign) * DAY + (value - days * DAY);
}

export function Instant_from(text: string): number {
  return found(instantIn(text));
}

export function Instant_fromEpochMilliseconds(value: number): number {
  return found(Number.isInteger(value) ? near(value) : 0 / 0);
}

export function Instant_epochMilliseconds(instant: number): number {
  return instant;
}

export function Instant_add(instant: number, duration: Duration): number {
  return found(near(instant + elapsed(checked(duration))));
}

export function Instant_subtract(instant: number, duration: Duration): number {
  return found(near(instant - elapsed(checked(duration))));
}

export function Instant_toString(instant: number): string {
  return localText(near(instant)) + fractionText(instant) + "Z";
}

export function Instant_toZonedDateTimeISO(
  instant: number,
  zone: string,
): Zoned {
  return { instant, zone: zoneNamed(zone) };
}

function zoneNamed(zone: string): string {
  const name = TimeZone.name(zone);
  if (name === undefined) throw new Error("Unknown time zone");
  return name;
}

export function PlainDate_from(text: string): number {
  return found(dayIn(text));
}

export function PlainDate_new(
  year: number,
  month: number,
  dayOfMonth: number,
): number {
  return found(day(dayOf(whole(year), whole(month), whole(dayOfMonth))));
}

/** Drops the fraction of a number, as the constructors of `Temporal` do. */
function whole(value: number): number {
  return Math.trunc(value);
}

export function PlainDate_year(days: number): number {
  return civil(days).year;
}

export function PlainDate_month(days: number): number {
  return civil(days).month;
}

export function PlainDate_day(days: number): number {
  return civil(days).day;
}

/** From 1 for Monday to 7 for Sunday. */
export function PlainDate_dayOfWeek(days: number): number {
  const since = valid(day(days)) + 3;
  return since - Math.floor(since / 7) * 7 + 1;
}

export function PlainDate_daysInMonth(days: number): number {
  const { year, month } = civil(days);
  return lastDay(year, month);
}

export function PlainDate_add(days: number, duration: Duration): number {
  return found(day(moved(days, checked(duration), 1)));
}

export function PlainDate_subtract(days: number, duration: Duration): number {
  return found(day(moved(days, checked(duration), -1)));
}

export function PlainDate_until(days: number, other: number): {
  days: number;
} {
  return { days: other - days };
}

export function PlainDate_since(days: number, other: number): {
  days: number;
} {
  return { days: days - other };
}

export function PlainDate_toString(days: number): string {
  return dateText(days);
}

export function PlainDate_toPlainDateTime(days: number): number {
  return found(local(days * DAY));
}

/** The start of the day, which is not always midnight. */
export function PlainDate_toZonedDateTime(days: number, zone: string): Zoned {
  const name = zoneNamed(zone);
  return {
    instant: found(TimeZone.instant(name, days * DAY, true) ?? 0 / 0),
    zone: name,
  };
}

export function PlainDateTime_from(text: string): number {
  return found(local(localIn(text)));
}

export function PlainDateTime_new(
  year: number,
  month: number,
  dayOfMonth: number,
  hour?: number,
  minute?: number,
  second?: number,
  millisecond?: number,
): number {
  return found(local(
    dayOf(whole(year), whole(month), whole(dayOfMonth)) * DAY +
      clock(
        whole(hour ?? 0),
        whole(minute ?? 0),
        whole(second ?? 0),
        whole(millisecond ?? 0),
      ),
  ));
}

export function PlainDateTime_year(value: number): number {
  return civil(Math.floor(value / DAY)).year;
}

export function PlainDateTime_month(value: number): number {
  return civil(Math.floor(value / DAY)).month;
}

export function PlainDateTime_day(value: number): number {
  return civil(Math.floor(value / DAY)).day;
}

export function PlainDateTime_dayOfWeek(value: number): number {
  return PlainDate_dayOfWeek(Math.floor(value / DAY));
}

export function PlainDateTime_daysInMonth(value: number): number {
  return PlainDate_daysInMonth(Math.floor(value / DAY));
}

export function PlainDateTime_hour(value: number): number {
  return Math.floor((value - Math.floor(value / DAY) * DAY) / 3600000);
}

export function PlainDateTime_minute(value: number): number {
  return Math.floor((value - Math.floor(value / 3600000) * 3600000) / 60000);
}

export function PlainDateTime_second(value: number): number {
  return Math.floor((value - Math.floor(value / 60000) * 60000) / 1000);
}

export function PlainDateTime_millisecond(value: number): number {
  return value - Math.floor(value / 1000) * 1000;
}

export function PlainDateTime_add(value: number, duration: Duration): number {
  const by = checked(duration);
  return found(local(movedLocal(value, by, 1) + elapsed(by)));
}

export function PlainDateTime_subtract(
  value: number,
  duration: Duration,
): number {
  const by = checked(duration);
  return found(local(movedLocal(value, by, -1) - elapsed(by)));
}

export function PlainDateTime_toString(value: number): string {
  return localText(value) + fractionText(value);
}

export function PlainDateTime_toPlainDate(value: number): number {
  return Math.floor(value / DAY);
}

export function PlainDateTime_toZonedDateTime(
  value: number,
  zone: string,
): Zoned {
  const name = zoneNamed(zone);
  return {
    instant: found(TimeZone.instant(name, value, false) ?? 0 / 0),
    zone: name,
  };
}

/** The seconds ahead of UTC. A stored zone can be one that no table has. */
function ahead(at: Zoned): number {
  const offset = TimeZone.offset(at.zone, valid(near(at.instant)));
  if (offset === undefined) throw new Error("Unknown time zone");
  return offset;
}

export function ZonedDateTime_from(text: string): Zoned {
  return required<Zoned>(ZonedDateTime_decode(text));
}

export function ZonedDateTime_epochMilliseconds(at: Zoned): number {
  return at.instant;
}

export function ZonedDateTime_timeZoneId(at: Zoned): string {
  return at.zone;
}

export function ZonedDateTime_offset(at: Zoned): string {
  const seconds = ahead(at);
  const rest = Math.abs(seconds) % 60;
  return offsetText(seconds) + (rest === 0 ? "" : ":" + digits(rest, 2));
}

/** An offset to the minute. */
function offsetText(seconds: number): string {
  const minutes = Math.floor(Math.abs(seconds) / 60);
  return (seconds < 0 ? "-" : "+") + digits(Math.floor(minutes / 60), 2) +
    ":" + digits(minutes % 60, 2);
}

export function ZonedDateTime_toInstant(at: Zoned): number {
  return at.instant;
}

export function ZonedDateTime_toPlainDateTime(at: Zoned): number {
  return at.instant + ahead(at) * 1000;
}

export function ZonedDateTime_toPlainDate(at: Zoned): number {
  return Math.floor(ZonedDateTime_toPlainDateTime(at) / DAY);
}

export function ZonedDateTime_year(at: Zoned): number {
  return PlainDateTime_year(ZonedDateTime_toPlainDateTime(at));
}

export function ZonedDateTime_month(at: Zoned): number {
  return PlainDateTime_month(ZonedDateTime_toPlainDateTime(at));
}

export function ZonedDateTime_day(at: Zoned): number {
  return PlainDateTime_day(ZonedDateTime_toPlainDateTime(at));
}

export function ZonedDateTime_dayOfWeek(at: Zoned): number {
  return PlainDateTime_dayOfWeek(ZonedDateTime_toPlainDateTime(at));
}

export function ZonedDateTime_daysInMonth(at: Zoned): number {
  return PlainDateTime_daysInMonth(ZonedDateTime_toPlainDateTime(at));
}

export function ZonedDateTime_hour(at: Zoned): number {
  return PlainDateTime_hour(ZonedDateTime_toPlainDateTime(at));
}

export function ZonedDateTime_minute(at: Zoned): number {
  return PlainDateTime_minute(ZonedDateTime_toPlainDateTime(at));
}

export function ZonedDateTime_second(at: Zoned): number {
  return PlainDateTime_second(ZonedDateTime_toPlainDateTime(at));
}

export function ZonedDateTime_millisecond(at: Zoned): number {
  return PlainDateTime_millisecond(ZonedDateTime_toPlainDateTime(at));
}

export function ZonedDateTime_startOfDay(at: Zoned): Zoned {
  return PlainDate_toZonedDateTime(ZonedDateTime_toPlainDate(at), at.zone);
}

export function ZonedDateTime_withTimeZone(at: Zoned, zone: string): Zoned {
  return { instant: at.instant, zone: zoneNamed(zone) };
}

export function ZonedDateTime_add(at: Zoned, duration: Duration): Zoned {
  return later(at, checked(duration), 1);
}

export function ZonedDateTime_subtract(at: Zoned, duration: Duration): Zoned {
  return later(at, checked(duration), -1);
}

/** Moves the local date first and lets the time of day pass after that. */
function later(at: Zoned, duration: Duration, sign: number): Zoned {
  const dated = (duration.years ?? 0) !== 0 || (duration.months ?? 0) !== 0 ||
    (duration.weeks ?? 0) !== 0 || (duration.days ?? 0) !== 0;
  let start = at.instant;
  if (dated) {
    const moved = movedLocal(ZonedDateTime_toPlainDateTime(at), duration, sign);
    start = TimeZone.instant(at.zone, found(local(moved)), false) ?? 0 / 0;
  }
  return {
    instant: found(near(start + sign * elapsed(duration))),
    zone: at.zone,
  };
}

export function ZonedDateTime_toString(at: Zoned): string {
  const value = ZonedDateTime_toPlainDateTime(at);
  return localText(value) + fractionText(value) +
    offsetText(minute(ahead(at) * 1000) / 1000) + "[" + at.zone + "]";
}

/** Orders two values as a sort needs it. */
function order(one: number, two: number): number {
  return one < two ? -1 : one > two ? 1 : 0;
}

export function Instant_compare(one: number, two: number): number {
  return order(one, two);
}

export function PlainDate_compare(one: number, two: number): number {
  return order(one, two);
}

export function PlainDateTime_compare(one: number, two: number): number {
  return order(one, two);
}

export function ZonedDateTime_compare(one: Zoned, two: Zoned): number {
  return order(one.instant, two.instant);
}

export function Instant_equals(one: number, two: number): boolean {
  return one === two;
}

export function PlainDate_equals(one: number, two: number): boolean {
  return one === two;
}

export function PlainDateTime_equals(one: number, two: number): boolean {
  return one === two;
}
