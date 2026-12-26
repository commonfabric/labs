/** Places the rows of a network, and the window through which it is seen. */

import {
  dateOf,
  dayNumber,
  daysInMonth,
  monthOf,
  shifted,
  written,
  yearOf,
} from "./calendar.ts";
import {
  across,
  bar,
  DAY,
  down,
  HEAD,
  LEVEL,
  percent,
  type Place,
  stopBox,
} from "./geometry.ts";
import type { Line, Stop, Zoom } from "./state.ts";

/**
 * The height of the strip that holds the stops, in pixels. `STRIP` repeats it.
 * What is lower on the map hangs out of the strip.
 */
const HEIGHT = 676;

/** The lowest level that has room for its names above the bottom edge. */
const LOWEST = 47;

/** The height of the map. It grows when a line is lower than `LOWEST`. */
export function mapHeight(lines: Line[]): number {
  const lowest = lines.reduce((most, line) => Math.max(most, line.level), 0);
  // The key of the map stands below the names of the lowest line.
  return lowest > LOWEST ? down(lowest) + 104 : HEIGHT;
}

//
// The window
//

/** How many months are in view at once. */
export function monthsIn(zoom: Zoom): number {
  return zoom === "year" ? 12 : zoom === "season" ? 3 : 1;
}

/** The first month in view, counted from January of the first year. */
export function firstMonth(zoom: Zoom, month: number): number {
  const count = monthsIn(zoom);
  return Math.floor(month / count) * count;
}

function monthStart(month: number, year: number): string {
  return written(year + Math.floor(month / 12), month % 12 + 1, 1);
}

/** How the whole strip of two years lies behind the window, in percent. */
type Window = { left: number; scale: number };

function windowAt(zoom: Zoom, month: number, year: number): Window {
  const first = firstMonth(zoom, month);
  if (zoom === "year") return { left: first / 12 * -100, scale: 1 };
  const scale = zoom === "season" ? 4.1 : 12;
  const edge = zoom === "season" ? 3 : 4;
  return { left: edge - across(monthStart(first, year), year) * scale, scale };
}

/** What the window shows, for `STRIP` and the names on it. */
export function viewOf(zoom: Zoom, month: number, year: number): string {
  const { left, scale } = windowAt(zoom, month, year);
  const names = zoom === "year"
    ? "--wide:84px;--half:42px;--type:11px;--row:12px;--dates:none"
    : zoom === "season"
    ? "--wide:128px;--half:64px;--type:13px;--row:14px;--dates:block"
    : "--wide:190px;--half:95px;--type:15px;--row:17px;--dates:block";
  return `--left:${percent(left)};--width:${
    percent(scale * 100)
  };${names};--year:transparent;--year-ink:#14213d;--season:transparent;` +
    `--season-ink:#14213d;--month:transparent;--month-ink:#14213d;` +
    `--${zoom}:#14213d;--${zoom}-ink:#ffffff`;
}

/** The date on which column `column` of the window starts, or "". */
function columnStart(
  column: number,
  zoom: Zoom,
  month: number,
  year: number,
): string {
  const first = firstMonth(zoom, month);
  if (zoom === "year") {
    return column < 12 ? monthStart(first + column, year) : "";
  }
  const start = monthStart(first, year);
  const date = shifted(start, zoom === "season" ? column * 7 : column);
  return date < monthStart(first + monthsIn(zoom), year) ? date : "";
}

/** The widths of the months of one year, for a grid. */
const MONTHS = "31fr 28.25fr 31fr 30fr 31fr 30fr 31fr 31fr 30fr 31fr 30fr 31fr";

/**
 * The row of columns over the window, for a stop that is being moved. A view
 * that needs fewer than 31 leaves the others in rows below, which are hidden.
 */
export function columnsStyle(zoom: Zoom, month: number, year: number): string {
  const { left, scale } = windowAt(zoom, month, year);
  const start = across(monthStart(firstMonth(zoom, month), year), year);
  // From July on a season has 92 days, so that a week begins on its last one.
  const weeks = month % 12 < 6 ? 13 : 14;
  const days = zoom === "year" ? 365.25 : zoom === "season" ? weeks * 7 : 31;
  return `position:absolute;top:${HEAD - 18}px;bottom:0;left:${
    percent(start * scale + left)
  };width:${
    percent(days * DAY * scale)
  };overflow:hidden;display:grid;grid-template-rows:100%;` +
    `grid-template-columns:${
      zoom === "year"
        ? MONTHS
        : zoom === "season"
        ? `repeat(${weeks}, 1fr)`
        : "repeat(31, 1fr)"
    }`;
}

/** The months from January of `year` to a date. */
export function monthOn(date: string, year: number): number {
  return (yearOf(date) - year) * 12 + monthOf(date) - 1;
}

/** The day a stop from `date` gets in a column. It keeps its day or weekday. */
export function droppedOn(
  date: string,
  column: number,
  zoom: Zoom,
  month: number,
  year: number,
): string {
  const start = columnStart(column, zoom, month, year);
  if (start === "") return "";
  if (zoom === "month") return start;
  const day = dayNumber(start);
  if (zoom === "season") {
    return dateOf(day + (dayNumber(date) - day + 7000) % 7);
  }
  return dateOf(
    day + Math.min(daysInMonth(start), Number(date.slice(8, 10))) - 1,
  );
}

//
// What is on the strip
//

function placed(stop: Stop, year: number): Place {
  return { x: across(stop.date, year), y: down(stop.level) };
}

/** The name of a month from January of the year on the map, as `JAN`. */
export function monthName(month: number): string {
  const at = month % 12 * 3;
  return "JANFEBMARAPRMAYJUNJULAUGSEPOCTNOVDEC".slice(at, at + 3);
}

/**
 * The row of 24 months on the strip. The space between two years is as wide as
 * 36 days.
 */
export const MONTHS_STYLE =
  "position:absolute;top:0;bottom:-600px;left:4.6%;width:191%;display:grid;grid-template-columns:31fr 28.25fr 31fr 30fr 31fr 30fr 31fr 31fr 30fr 31fr 30fr 31fr 36.12fr 31fr 28.25fr 31fr 30fr 31fr 30fr 31fr 31fr 30fr 31fr 30fr 31fr";

/** The column of one of the 24 months. */
export function monthStyle(month: number): string {
  const shade = month % 2 * 7;
  return `grid-row:1;grid-column:${month + 1 + Math.floor(month / 12)};` +
    `background-color:${"#f1f4f8#ffffff".slice(shade, shade + 7)}`;
}

/** The stops of one line, in the order of the year. */
export function along(stops: Stop[], line: number): Stop[] {
  return stops.filter((stop) => stop.line === line)
    .toSorted((a, b) => a.date < b.date ? -1 : 1);
}

/** The stop before `stop` on its line. */
export function stopBefore(stop: Stop, stops: Stop[]): Stop | undefined {
  return stops.filter((other) =>
    other.line === stop.line && other.date < stop.date
  ).toSorted((a, b) => a.date < b.date ? -1 : 1).at(-1);
}

/**
 * The date and level of the stop before `stop` on its line, such as
 * `2026-02-03 14`, or "" at the first one.
 */
export function placeBefore(stop: Stop, stops: Stop[]): string {
  return stops.filter((other) =>
    other.line === stop.line && other.date < stop.date
  ).map((other) => `${other.date} ${other.level}`)
    .reduce((latest, place) => place > latest ? place : latest, "");
}

const POST = "width:6px;height:20px";

/** The track from the edge of the map to a line's first stop. */
export function leadStyle(first: Stop, earlier: boolean, year: number): string {
  const { x, y } = placed(first, year);
  return earlier
    ? bar("0%", percent(x), y)
    : `position:absolute;left:calc(${percent(x)} - 3px);top:${
      y - 10
    }px;${POST}`;
}

/** The track after a line's last stop, or the bar at its terminus. */
export function tailStyle(last: Stop, ended: boolean, year: number): string {
  const { x, y } = placed(last, year);
  return ended
    ? `position:absolute;left:calc(${percent(x)} - 3px);top:${y - 10}px;${POST}`
    : bar(percent(x), percent(200 - x), y);
}

/** The number at the start of a line whose stops usually are on `home`. */
export function numberStyle(
  first: Stop,
  earlier: boolean,
  home: number,
  year: number,
): string {
  const { x, y } = placed(first, year);
  // A line that starts beside another one keeps clear of its number.
  return `position:absolute;left:${
    earlier
      ? first.level === home ? "10px" : "38px"
      : `calc(${percent(x)} - 34px)`
  };top:${y - 12}px;width:24px;height:24px`;
}

export function stationStyle(
  stop: Stop,
  year: number,
  raised: boolean,
): string {
  return `${stopBox(placed(stop, year), stop.side, HEIGHT)}${
    raised ? ";z-index:4" : ""
  }`;
}

/** Where a stop is, as text for `ringStyle()`: `2026-02-03 14 above`. */
export function spotOf(stop: Stop): string {
  return `${stop.date} ${stop.level} ${stop.meets}`;
}

/** The ring around the stop at a spot. */
export function ringStyle(spot: string, year: number): string {
  const x = across(spot.slice(0, 10), year);
  const y = down(Number(spot.slice(11).split(" ").at(0) ?? "0"));
  const alone = spot.endsWith("none");
  return `position:absolute;left:calc(${percent(x)} - 15px);top:${
    y - 15 - (spot.endsWith("above") ? LEVEL : 0)
  }px;width:30px;height:${alone ? 30 : 30 + LEVEL}px`;
}

/** The plate over the closed track between two stops, centered on it. */
export function plateStyle(before: Stop, stop: Stop, year: number): string {
  const middle = (across(before.date, year) + across(stop.date, year)) / 2;
  return `position:absolute;left:calc(${percent(middle)} - 75px);top:${
    down(stop.level) - 15
  }px;width:150px;height:30px`;
}

/** How far down the card of the open stop begins. */
function cardTop(stop: Stop, year: number, tall: boolean): number {
  const { y } = placed(stop, year);
  return Math.max(34, Math.min(y - 110, HEIGHT - (tall ? 560 : 380)));
}

/** The row across the map that holds the card. It has no height. */
export function cardRow(stop: Stop, year: number, tall: boolean): string {
  return `position:absolute;z-index:9;left:0;right:0;top:${
    cardTop(stop, year, tall)
  }px;height:0;display:flex;align-items:flex-start`;
}

/**
 * The space before the card in its row. It puts the card beside the stop, on
 * the side of the window with more room.
 */
export function cardSpace(
  stop: Stop,
  zoom: Zoom,
  month: number,
  year: number,
): string {
  const { x } = placed(stop, year);
  const { left, scale } = windowAt(zoom, month, year);
  const right = x * scale + left < 55;
  return `flex:0 0 calc(${percent(x)} ${right ? "+ 30px" : "- 370px"})`;
}

/**
 * The card of the open stop. Where a narrow screen shows only a part of the
 * map, the card stays inside that part.
 */
export function cardStyle(stop: Stop, year: number, tall: boolean): string {
  return `position:sticky;left:14px;right:14px;flex:0 0 auto;width:340px;max-height:${
    HEIGHT - cardTop(stop, year, tall) - 16
  }px`;
}

/**
 * The day of the month a stop from `date` would get in each column, two
 * characters for each.
 */
export function columnDays(
  date: string,
  zoom: Zoom,
  month: number,
  year: number,
): string {
  return [
    ...[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    ...[16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30],
  ].map((column) =>
    droppedOn(date, column, zoom, month, year).slice(8).padStart(2, " ")
  ).join("");
}
