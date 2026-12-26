/** Places the stops of a given line, and turns them into text. */

import { dateOf, dayNumber, shifted, short } from "./calendar.ts";
import { across, bar, down, percent, type Side, stopBox } from "./geometry.ts";
import type { GivenStop } from "./given-state.ts";
import { sideInTurn } from "./places.ts";
import { type Entry, readTimetable, writeTimetable } from "./timetable.ts";

/** Pixels from the top of the map of one line to its bottom edge. */
export const GIVEN_HEIGHT = 214;

/** The level its track is on. */
export const GIVEN_LEVEL = 6;

/** The empty track, which shows while the line is still closed. */
export const GIVEN_TRACK =
  "position:absolute;left:0;top:111px;width:100%;height:10px;background-color:currentColor;opacity:0.35";

/** How many new stops the giver's map has room for. */
export const LATER_STOPS = 8;

/** How many texts about time without service the giver's map has room for. */
export const LATER_WORDS = 2;

/** What `GivenStop.origin` says of a stop that was in the text of the line. */
export function originOf(entry: Entry): string {
  return `${entry.date} ${entry.name}`;
}

/** The date of the stop before `stop`, or "" at the first one. */
function dateBefore(stop: GivenStop, stops: GivenStop[]): string {
  return stops.filter((other) => other.date < stop.date)
    .map((other) => other.date)
    .reduce((latest, date) => date > latest ? date : latest, "");
}

/** The track that reaches `stop` from the one before it. */
export function givenTrackStyle(
  stop: GivenStop,
  stops: GivenStop[],
  year: number,
): string {
  const before = dateBefore(stop, stops);
  const to = across(stop.date, year);
  // A first stop in January is on a line that was running before.
  const from = before !== "" ? across(before, year) : to < 13 ? 0 : to - 2;
  return bar(percent(from), percent(to - from), down(GIVEN_LEVEL));
}

/** Where the name of `stop` stands. The names take turns along the line. */
export function givenSide(stop: GivenStop, stops: GivenStop[]): Side {
  return sideInTurn(stops.filter((other) => other.date < stop.date).length);
}

/** The box of a stop. */
export function givenStationStyle(
  stop: GivenStop,
  side: Side,
  year: number,
): string {
  return stopBox(
    { x: across(stop.date, year), y: down(GIVEN_LEVEL) },
    side,
    GIVEN_HEIGHT,
  );
}

/** The plate over the closed track before `stop`. */
export function givenPlateStyle(
  stop: GivenStop,
  stops: GivenStop[],
  year: number,
): string {
  const before = dateBefore(stop, stops);
  const middle = (across(before === "" ? stop.date : before, year) +
    across(stop.date, year)) / 2;
  return `position:absolute;left:calc(${percent(middle)} - 75px);top:${
    down(GIVEN_LEVEL) - 15
  }px;width:150px;height:30px`;
}

/** `Feb 3 – May 17`, the days without service before `stop`. */
export function givenClosedFor(stop: GivenStop, stops: GivenStop[]): string {
  const before = dateBefore(stop, stops);
  const until = short(shifted(stop.date, -1));
  return before === ""
    ? `until ${until}`
    : `${short(shifted(before, 1))} – ${until}`;
}

/** The text a new network starts from, in which the giver is line 2. */
export function givenText(
  stops: GivenStop[],
  giver: string,
  year: number,
  owner: string,
): string {
  return writeTimetable({
    number: 2,
    name: giver,
    color: "blue",
    year,
    giver: owner,
    stops: stops.toSorted((a, b) => a.date < b.date ? -1 : 1).map((stop) => ({
      date: stop.date,
      name: stop.name,
      note: stop.note,
      closed: stop.closed,
    })),
  });
}

/** A place to the left of the map, where nothing shows. */
const NOWHERE = "-50.000%";

/**
 * How far `date` is across the map, as eight characters such as `060.274%`.
 * The map begins with its year.
 */
export function position(date: string, year: number): string {
  const at = across(date, year);
  return at < 0 ? NOWHERE : `${at.toFixed(3).padStart(7, "0")}%`;
}

/**
 * The stops a line has gained since it was given, for the map of who gave it.
 * Each takes 100 characters: 8 for its place across the map, and 92 for the
 * name. There are always `LATER_STOPS` of them.
 */
export function laterStops(stops: GivenStop[], year: number): string {
  const rows = stops.filter((stop) => stop.origin === "").map((stop) =>
    `${position(stop.date, year)}${stop.name}`.padEnd(100).slice(0, 100)
  );
  return `${rows.join("")}${NOWHERE.padEnd(100).repeat(LATER_STOPS)}`
    .slice(0, LATER_STOPS * 100);
}

/**
 * The stops, by date, whose time without service was written about since the
 * line was given. What `timetable` said about it does not count.
 */
export function explainedLater(
  stops: GivenStop[],
  timetable: string,
): GivenStop[] {
  const given = readTimetable(timetable).stops;
  return stops.filter((stop) =>
    (stop.closed ?? "") !== "" &&
    stop.closed !==
      given.find((entry) => originOf(entry) === stop.origin)?.closed
  ).toSorted((a, b) => a.date < b.date ? -1 : 1);
}

/**
 * What `explainedLater()` finds, 200 characters for each: 8 for the middle of
 * that time across the map, and 192 for the words. There are always
 * `LATER_WORDS` of them.
 */
export function laterWords(
  stops: GivenStop[],
  timetable: string,
  year: number,
): string {
  const rows = explainedLater(stops, timetable).map(
    (stop) => {
      const before = dateBefore(stop, stops);
      const from = dayNumber(before === "" ? stop.date : before);
      const middle = dateOf(Math.round((from + dayNumber(stop.date)) / 2));
      const words = (stop.closed ?? "").split("\n").join(" ");
      return `${position(middle, year)}${words}`.padEnd(200).slice(0, 200);
    },
  );
  return `${rows.join("")}${NOWHERE.padEnd(200).repeat(LATER_WORDS)}`
    .slice(0, LATER_WORDS * 200);
}
