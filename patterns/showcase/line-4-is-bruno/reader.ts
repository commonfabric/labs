/**
 * Reads events out of text copied from a calendar.
 *
 * It understands iCalendar files and rows that hold a date and a name, in any
 * of the usual ways of writing a date in English or Spanish. A row without a
 * date belongs to the date above it when that date stood alone, as in a copied
 * agenda. Everything else is returned as text it could not read.
 */

import { isDate, written } from "./calendar.ts";

export type Event = { date: string; name: string; note: string };

export type Reading = { events: Event[]; unread: string[] };

/** The month a word starts to name, or 0. */
function monthNamed(word: string): number {
  const start = word.toLowerCase().slice(0, 3);
  const english = "janfebmaraprmayjunjulaugsepoctnovdec".indexOf(start);
  if (start.length === 3 && english >= 0 && english % 3 === 0) {
    return english / 3 + 1;
  }
  return start === "ene"
    ? 1
    : start === "abr"
    ? 4
    : start === "ago"
    ? 8
    : start === "dic"
    ? 12
    : 0;
}

function fullYear(text: string, year: number): number {
  if (text === "") return year;
  return text.length === 2 ? 2000 + Number(text) : Number(text);
}

/** A date at the start of `row`, and the text after it. */
type Dated = { date: string; rest: string };

/**
 * `row` without a weekday in front, such as `Saturday,` or `sáb.`. The Spanish
 * `mar` is also March, so a weekday counts only when a whole date follows.
 */
function withoutWeekday(row: string): string {
  return row.replace(
    /^(?:mon|tue|wed|thu|fri|sat|sun|lun|mar|mi\S|jue|vie|s\Sb|dom)[^\s.,]*[.,]*\s+((?:\d{4}-|\d{1,2}[\/.-]\d|(?:\d{1,2}\S*\s+(?:de\s+)?)?(?:jan|ene|feb|mar|apr|abr|may|jun|jul|aug|ago|sep|oct|nov|dec|dic)).*)$/i,
    "$1",
  );
}

/**
 * Reads the date that starts a row. A date without a year is in `year`.
 *
 * Each way of writing a date turns a row it knows into its name and its parts
 * on rows of their own, and leaves any other row as it is.
 */
export function dated(source: string, year: number): Dated | undefined {
  const row = withoutWeekday(source.trim());
  const iso = row.replace(
    /^(\d{4})-(\d{1,2})-(\d{1,2})(?:T\d{2}:\d{2}\S*)?(.*)$/,
    "iso\n$1\n$2\n$3\n$4",
  ).split("\n");
  if (iso.length === 5) {
    return {
      date: written(numberAt(iso, 1), numberAt(iso, 2), numberAt(iso, 3)),
      rest: iso.at(4) ?? "",
    };
  }
  const plain = row.replace(
    /^(\d{1,2})[\/.-](\d{1,2})[\/.-](\d{4}|\d{2})(|\D.*)$/,
    "plain\n$1\n$2\n$3\n$4",
  ).split("\n");
  if (plain.length === 5) {
    // Day first, as in Spain, unless only month first makes a date.
    const first = numberAt(plain, 1);
    const second = numberAt(plain, 2);
    const monthFirst = second > 12 && first <= 12;
    return {
      date: written(
        fullYear(plain.at(3) ?? "", year),
        monthFirst ? first : second,
        monthFirst ? second : first,
      ),
      rest: plain.at(4) ?? "",
    };
  }
  const dayFirst = row.replace(
    /^(\d{1,2})[^\s\d]{0,3}\s+(?:de\s+)?([a-z]{3,10})\.?(?:,?\s+(?:del?\s+)?(\d{4}))?(|\D.*)$/i,
    "day\n$1\n$2\n$3\n$4",
  ).split("\n");
  const named = monthNamed(dayFirst.at(2) ?? "");
  if (dayFirst.length === 5 && named > 0) {
    return {
      date: written(
        fullYear(dayFirst.at(3) ?? "", year),
        named,
        numberAt(dayFirst, 1),
      ),
      rest: dayFirst.at(4) ?? "",
    };
  }
  const monthFirst = row.replace(
    /^([a-z]{3,10})\.?\s+(\d{1,2})(?:st|nd|rd|th)?(?:,?\s+(\d{4}))?(|\D.*)$/i,
    "month\n$1\n$2\n$3\n$4",
  ).split("\n");
  const month = monthNamed(monthFirst.at(1) ?? "");
  if (monthFirst.length === 5 && month > 0) {
    return {
      date: written(
        fullYear(monthFirst.at(3) ?? "", year),
        month,
        numberAt(monthFirst, 2),
      ),
      rest: monthFirst.at(4) ?? "",
    };
  }
  return undefined;
}

function numberAt(parts: string[], index: number): number {
  return Number(parts.at(index) ?? "");
}

/** `text` without the punctuation in front of it. */
function unpointed(text: string): string {
  return text.replace(/^[\s,:;|•*·–—-]+/, "");
}

/** `text` without the clock time in front of it. */
function unclocked(text: string): string {
  return unpointed(text.replace(
    /^(?:(?:at\s+|to\s+|a las\s+)?\d{1,2}[:.]\d{2}(?:\s*[ap]\.?m\.?|\s*h)?|\d{1,2}\s*[ap]\.?m\.?|all[ -]day|todo el d\Sa)/i,
    "",
  ));
}

/** What a row says besides its date and the times it starts and ends. */
export function untimed(text: string): string {
  const started = unclocked(unpointed(text));
  const ended = unclocked(started);
  return ended.trim();
}

/** An iCalendar value with its escapes undone. */
function unescaped(value: string): string {
  return value.replace(/\\n/gi, "\n").replace(/\\([,;\\])/g, "$1").trim();
}

/**
 * The value of the first property called `name` in an iCalendar event. A file
 * can write the name in lower case.
 */
function property(event: string, name: string): string {
  const row = event.split("\n").find((line) => {
    const start = line.slice(0, name.length + 1).toUpperCase();
    return start === `${name}:` || start === `${name};`;
  }) ?? "";
  return row.slice(row.indexOf(":") + 1).trim();
}

function readCalendarFile(text: string): Reading {
  // A long row continues on the next one after a space.
  const flat = text.replace(/\r\n/g, "\n").replace(/\n[ \t]/g, "");
  const blocks = flat.split(/BEGIN:VEVENT/i).slice(1).map((block) => {
    const event = block.split(/END:VEVENT/i).at(0) ?? "";
    const start = property(event, "DTSTART");
    const date = `${start.slice(0, 4)}-${start.slice(4, 6)}-${
      start.slice(6, 8)
    }`;
    return {
      date: isDate(date) ? date : "",
      name: unescaped(property(event, "SUMMARY")),
      note: unescaped(property(event, "DESCRIPTION")).slice(0, 280),
    };
  });
  return {
    events: blocks.filter((block) => block.date !== "" && block.name !== ""),
    unread: blocks.filter((block) => block.date === "" || block.name === "")
      .map((block) =>
        block.name === "" ? "An event without a name" : block.name
      ),
  };
}

/** How many rows below a date that stands alone can belong to it. */
const AGENDA = 12;

function readRows(text: string, year: number): Reading {
  const rows = text.split("\n").filter((row) => row.trim() !== "").map(
    (row) => {
      const start = dated(row, year);
      const date = start !== undefined && isDate(start.date) ? start.date : "";
      return {
        text: row.trim(),
        date,
        name: untimed(start === undefined || date === "" ? row : start.rest),
        // It starts as a date does, but there is no such day.
        wrong: start !== undefined && date === "",
      };
    },
  );
  const placed = rows.map((row, index) => {
    const above = rows.slice(Math.max(0, index - AGENDA), index)
      .filter((other) => other.date !== "").at(-1);
    const heading = above !== undefined && above.name === "" ? above.date : "";
    return {
      text: row.text,
      name: row.name,
      date: row.wrong ? "" : row.date === "" ? heading : row.date,
    };
  }).filter((row) => row.name !== "");
  return {
    events: placed.filter((row) => row.date !== "")
      .map((row) => ({ date: row.date, name: row.name, note: "" })),
    unread: placed.filter((row) => row.date === "").map((row) => row.text),
  };
}

/** `text` without the calendar files in it. */
function outsideFiles(text: string): string {
  return text.replace(/BEGIN:VCALENDAR[\s\S]*?END:VCALENDAR/gi, "")
    .replace(/BEGIN:VEVENT[\s\S]*?END:VEVENT/gi, "");
}

/** Every event in `text`, and the parts that are not events. */
export function readCalendar(text: string, year: number): Reading {
  const files = readCalendarFile(text);
  const rows = readRows(outsideFiles(text), year);
  return {
    events: [...files.events, ...rows.events],
    unread: [...files.unread, ...rows.unread],
  };
}
