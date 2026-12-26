/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** What the functions for text and days make of `text`, for `text.test.tsx`. */

import {
  type Default,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

import { long, shifted } from "./calendar.ts";
import { position } from "./given-words.ts";
import { readCalendar } from "./reader.ts";
import { readTimetable, writeTimetable } from "./timetable.ts";

interface State {
  text: Default<string, "">;
}

export default pattern((s: PatternState<State>) => {
  const reading = readCalendar(s.text, 2026);
  const line = readTimetable(s.text);
  return {
    events: reading.events.map((event) => ({
      date: event.date,
      name: event.name,
      note: event.note,
    })),
    unread: reading.unread.join("\n"),
    /** The text of a line, read and written again. */
    line: writeTimetable(line),
    stops: line.stops.length,
    day: long(s.text.slice(0, 10)),
    next: shifted(s.text.slice(0, 10), 1),
    place: position(s.text.slice(0, 10), 2026),
    [UI]: <p>{s.text}</p>,
  };
});
