/** Turns the rows of a network into the words and colors on its page. */

import { dayNumber, monthName, shifted, short, yearOf } from "./calendar.ts";
import { onStrong, pale, strong } from "./colors.ts";
import { along, firstMonth, monthsIn, stopBefore } from "./layout.ts";
import type { Line, Stop, Zoom } from "./state.ts";
import { writeTimetable } from "./timetable.ts";

/** The most lines a map has room for. */
export const MOST_LINES = 12;

/**
 * The colors of the lines, for the page to define. For line 4 they are `--b4`
 * at full strength, `--q4` while it is in the background, and `--o4` for the
 * number printed on it.
 */
export function plates(lines: Line[]): string {
  return lines.map((line) =>
    `--b${line.number}:${strong(line.color)};--q${line.number}:${
      pale(line.color)
    };--o${line.number}:${onStrong(line.color)}`
  ).join(";");
}

/**
 * Which lines are lit, for the page to define inside `plates()`. For line 4
 * they are `--l4` for its track, `--t4` for the names on it, and `--k4` and
 * `--j4` for its button. It needs no row of the network, so that the browser
 * can light a line as soon as its button is pressed.
 */
export function lights(chosen: number): string {
  if (chosen === 0) return "";
  const dim = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12].map((n) =>
    `--l${n}:var(--q${n});--t${n}:#a9b3c1;--k${n}:transparent;--j${n}:#14213d`
  ).join(";");
  return `${dim};--l${chosen}:var(--b${chosen});--t${chosen}:#14213d;` +
    `--k${chosen}:#14213d;--j${chosen}:#ffffff`;
}

/** `Feb 3 – May 17`, the days between two stops. */
export function between(before: string, after: string): string {
  return `${short(shifted(before, 1))} – ${short(shifted(after, -1))}`;
}

/** `Feb 3 – May 17`, the days between `stop` and the one before it. */
export function closedFor(stop: Stop, stops: Stop[]): string {
  return between(stopBefore(stop, stops)?.date ?? stop.date, stop.date);
}

/** The months in view, such as `April to June 2026`. */
export function inView(zoom: Zoom, month: number, year: number): string {
  const first = firstMonth(zoom, month);
  const last = first + monthsIn(zoom) - 1;
  const shown = year + Math.floor(first / 12);
  const from = monthName(first % 12 + 1);
  return zoom === "year"
    ? String(shown)
    : zoom === "month"
    ? `${from} ${shown}`
    : `${from} to ${monthName(last % 12 + 1)} ${shown}`;
}

/** Days of `year` without service before a stop, or 0. */
function daysClosed(stop: Stop, stops: Stop[], year: number): number {
  const before = stopBefore(stop, stops)?.date ?? stop.date;
  const eve = `${year - 1}-12-31`;
  const next = `${year + 1}-01-01`;
  const from = before > eve ? before : eve;
  const until = stop.date < next ? stop.date : next;
  return Math.max(0, dayNumber(until) - dayNumber(from) - 1);
}

/** How many days of `year` lie on a closed track. */
export function closedDays(stops: Stop[], year: number): number {
  return stops.filter((stop) => stop.closed !== undefined)
    .map((stop) => daysClosed(stop, stops, year))
    .reduce((sum, days) => sum + days, 0);
}

export function stopsIn(stops: Stop[], year: number): number {
  return stops.filter((stop) => yearOf(stop.date) === year).length;
}

/** How many times two lines meet in `year`. */
export function meetingsIn(stops: Stop[], year: number): number {
  return stops.filter((stop) =>
    stop.shared !== undefined && yearOf(stop.date) === year
  ).length;
}

/** How many times the line `number` meets another. */
export function meetingsOf(stops: Stop[], number: number): number {
  return stops.filter((stop) =>
    stop.shared === number ||
    stop.line === number && stop.shared !== undefined
  ).length;
}

/** Whether the lines of two stops meet there. */
export function meet(one: Stop, other: Stop | undefined): boolean {
  return other !== undefined && one.date === other.date &&
    one.line !== other.line &&
    (one.shared === other.line || other.shared === one.line);
}

/** What to say about the closed track before `stop`, or "". */
export function whyClosed(stop: Stop, before: Stop | undefined): string {
  return before === undefined
    ? ""
    : `No service before this stop, ${between(before.date, stop.date)}. ${
      stop.closed ?? ""
    }`;
}

/** The line with the most stops in `year` and how many, such as `Work, 17`. */
export function busiest(stops: Stop[], lines: Line[], year: number): string {
  const most = lines.map((line) => ({
    name: line.name,
    count:
      stops.filter((stop) =>
        stop.line === line.number && yearOf(stop.date) === year
      ).length,
  })).toSorted((a, b) => b.count - a.count).at(0);
  return most === undefined ? "" : `${most.name}, ${most.count}`;
}

/** `1 stop`, `2 stops`. */
export function count(number: number, one: string, more: string): string {
  return `${number} ${number === 1 ? one : more}`;
}

/** The text a line is given as. */
export function lineText(
  line: Line,
  stops: Stop[],
  year: number,
  giver: string,
): string {
  return writeTimetable({
    number: line.number,
    name: line.name,
    color: line.color,
    year,
    giver,
    stops: along(stops, line.number).map((stop) => ({
      date: stop.date,
      name: stop.name,
      note: stop.note,
      closed: stop.closed,
    })),
  });
}
