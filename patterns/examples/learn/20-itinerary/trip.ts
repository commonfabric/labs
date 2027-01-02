import { cityOf } from "./cities.ts";

export type Kind = "Flight" | "Train" | "Bus" | "Ferry" | "Drive";

/** One way from a city to the next. */
export interface Leg {
  kind: Kind;
  from: string;
  /** The departure as a point in time, in milliseconds since 1970. */
  leaves: number;
  to: string;
  /** The arrival, in milliseconds since 1970. */
  lands: number;
}

/** What the timeline says about one leg. */
export interface Entry {
  /** What happens between the leg before and this one. */
  before: string;
  departs: string;
  departsOn: string;
  /** The same moment at home, such as "Fri 04:10". Empty in the home city. */
  departsAtHome: string;
  arrives: string;
  arrivesOn: string;
  arrivesAtHome: string;
  minutes: number;
  notes: string;
}

/**
 * The point in time at which the clock of a city shows a text such as
 * "2027-03-11T21:00". This is a lot of work for the runtime. So a handler does
 * it once, and the page only goes the other way, with `atCity`.
 *
 * In the night when the clocks go back, a clock shows some times twice. This
 * takes the first of the two. In the night when they go forward, some times are
 * left out, and 02:30 then counts as 03:30.
 */
export function pointInTime(time: string, city: string): number {
  return Temporal.PlainDateTime.from(time)
    .toZonedDateTime(cityOf(city).zone)
    .epochMilliseconds;
}

/** A point in time together with the clock of a city. */
function atCity(time: number, city: string): Temporal.ZonedDateTime {
  return Temporal.Instant.fromEpochMilliseconds(time)
    .toZonedDateTimeISO(cityOf(city).zone);
}

/** How many minutes a clock is ahead of UTC. */
function offsetOf(time: Temporal.ZonedDateTime): number {
  // The offset is a text such as "+05:45" or "-10:00".
  const offset = time.offset;
  const sign = offset.startsWith("-") ? -1 : 1;
  return sign * (60 * Number(offset.slice(1, 3)) + Number(offset.slice(4, 6)));
}

/** Writes 430 as "7 h 10 min". */
export function inHours(minutes: number): string {
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  if (hours === 0) return `${rest} min`;
  return rest === 0 ? `${hours} h` : `${hours} h ${rest} min`;
}

/** Writes the time as "09:10". */
function clock(time: Temporal.ZonedDateTime): string {
  const { hour, minute } = time.toPlainDateTime();
  return `${String(hour).padStart(2, "0")}:${String(minute).padStart(2, "0")}`;
}

/** Writes the day as "Thu, Mar 11". */
function dayName(time: Temporal.ZonedDateTime): string {
  const days = "Mon Tue Wed Thu Fri Sat Sun".split(" ");
  const months = "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec".split(" ");
  const { dayOfWeek, month, day } = time.toPlainDate();
  return `${days[dayOfWeek - 1] ?? ""}, ${months[month - 1] ?? ""} ${day}`;
}

/** What the clock at home shows while the traveler is in another city. */
function atHome(moment: number, city: string, home: string): string {
  if (city === home) return "";
  const time = atCity(moment, home);
  return `${dayName(time).slice(0, 3)} ${clock(time)}`;
}

/**
 * Says that a city changed to or from daylight saving time between two points
 * in time. The same zone then has another offset.
 */
function clockChange(
  city: string,
  start: number,
  end: number,
  when: string,
): string {
  const change = offsetOf(atCity(end, city)) - offsetOf(atCity(start, city));
  if (change === 0) return "";
  const way = change > 0 ? "forward" : "back";
  const size = inHours(Math.abs(change));
  return ` The clocks in ${city} go ${way} by ${size} ${when}.`;
}

/** What a traveler should know about the clocks on a leg. */
function clockNotes({ from, leaves, to, lands }: Leg): string {
  let notes = "";
  const there = offsetOf(atCity(lands, to));
  const ahead = there - offsetOf(atCity(lands, from));
  if (ahead !== 0) {
    const way = ahead > 0 ? "ahead of" : "behind";
    notes += `${to} is ${inHours(Math.abs(ahead))} ${way} ${from}.`;
  }
  // A clock shows the point in time plus the offset of the city.
  const shown = (lands - leaves) / 60_000 + there -
    offsetOf(atCity(leaves, from));
  if (shown < 0) {
    notes += ` By the clock you arrive ${inHours(-shown)} before you leave.`;
  }
  return `${notes}${clockChange(to, leaves, lands, "on the way")}`.trim();
}

/** What happens between the arrival of a leg and the start of the next one. */
function between(before: Leg, next: Leg): string {
  const minutes = (next.leaves - before.lands) / 60_000;
  const city = next.from;
  if (minutes < 0) return "This leaves before you arrive. Check the times.";
  if (before.to !== city) {
    return `There is no way planned from ${before.to} to ${city}.`;
  }
  const nights = atCity(before.lands, city).toPlainDate()
    .until(atCity(next.leaves, city).toPlainDate()).days;
  const time = nights === 0
    ? inHours(minutes)
    : nights === 1
    ? "1 night"
    : `${nights} nights`;
  const change = clockChange(
    city,
    before.lands,
    next.leaves,
    "while you stay",
  );
  return `${time} in ${city}.${change}`;
}

/** Describes the legs, which have to be in the order of their departures. */
export function timelineOf(legs: readonly Leg[]): Entry[] {
  const home = legs[0]?.from ?? "";
  return legs.map((leg, i) => {
    const before = legs[i - 1];
    const start = atCity(leg.leaves, leg.from);
    const end = atCity(leg.lands, leg.to);
    return {
      before: before === undefined ? "" : between(before, leg),
      departs: clock(start),
      departsOn: dayName(start),
      departsAtHome: atHome(leg.leaves, leg.from, home),
      arrives: clock(end),
      arrivesOn: dayName(end),
      arrivesAtHome: atHome(leg.lands, leg.to, home),
      minutes: (leg.lands - leg.leaves) / 60_000,
      notes: clockNotes(leg),
    };
  });
}

/** The days of the trip, such as "Thu, Mar 11 to Thu, Mar 18". */
export function daysOf(timeline: readonly Entry[]): string {
  const first = timeline.at(0)?.departsOn ?? "";
  const last = timeline.at(-1)?.arrivesOn ?? "";
  return first === last ? first : `${first} to ${last}`;
}
