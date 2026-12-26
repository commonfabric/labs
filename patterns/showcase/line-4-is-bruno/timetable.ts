/**
 * A line as text, which is how a line is given.
 *
 * The first row is `number | name | color | year | giver`. Every other row is
 * `date | name | note`, or `No service | why` for closed track before the row
 * that follows. It never says that a stop is shared with another line.
 */

import { isDate } from "./calendar.ts";
import { type Color, colorNamed } from "./colors.ts";

/** What the text says of a stop. */
export type Entry = {
  date: string;
  name: string;
  note: string;
  closed?: string;
};

export type Timetable = {
  number: number;
  name: string;
  color: Color;
  year: number;
  giver: string;
  stops: Entry[];
};

/** Text that fits in one field of one row. */
function field(text: string): string {
  return text.trim().replace(/\s*\r?\n\s*/g, " ¶ ").replace(/\|/g, "/");
}

function unfield(text: string): string {
  return text.trim().replace(/ ¶ /g, "\n");
}

export function writeTimetable(line: Timetable): string {
  const rows = line.stops.map((stop) =>
    (stop.closed === undefined ? "" : `No service | ${field(stop.closed)}\n`) +
    `${stop.date} | ${field(stop.name)} | ${field(stop.note)}`
  );
  return `${line.number} | ${
    field(line.name)
  } | ${line.color} | ${line.year} | ${field(line.giver)}\n${rows.join("\n")}`;
}

/**
 * Reads what `writeTimetable()` wrote. It leaves out a stop on a day that does
 * not exist.
 */
export function readTimetable(text: string): Timetable {
  const rows = text.split("\n").map((row) => row.split("|"));
  const none: string[] = [];
  const head = rows.at(0) ?? none;
  const closed = (index: number) => {
    const before = rows.at(index) ?? none;
    return (before.at(0) ?? "").trim() === "No service"
      ? unfield(before.at(1) ?? "")
      : undefined;
  };
  return {
    number: Number((head.at(0) ?? "0").trim()),
    name: unfield(head.at(1) ?? ""),
    color: colorNamed((head.at(2) ?? "").trim()),
    year: Number((head.at(3) ?? "2026").trim()),
    giver: unfield(head.at(4) ?? ""),
    stops: rows.map((row, index) => ({
      date: (row.at(0) ?? "").trim(),
      name: unfield(row.at(1) ?? ""),
      note: unfield(row.at(2) ?? ""),
      closed: index > 1 ? closed(index - 1) : undefined,
    })).filter((_, index) => index > 0).filter((stop) => isDate(stop.date)),
  };
}
