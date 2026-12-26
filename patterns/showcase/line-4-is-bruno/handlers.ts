/** Every change a person makes to a network. */

import {
  type BlobRef,
  handler,
  type InstanceRef,
  type PatternState,
  type Principal,
} from "@commonfabric/pattern-language";

import { isDate } from "./calendar.ts";
import { type Color, colorNamed, palette } from "./colors.ts";
import type { Side } from "./geometry.ts";
import type { LinePage } from "./given-state.ts";
import {
  columnsStyle,
  droppedOn,
  firstMonth,
  monthOn,
  monthsIn,
  ringStyle,
  viewOf,
} from "./layout.ts";
import { profileName } from "./people.ts";
import { freeSide, nextSide, sideInTurn } from "./places.ts";
import { readCalendar } from "./reader.ts";
import type { Found, State, Stop, Tool } from "./state.ts";
import { readTimetable } from "./timetable.ts";
import { lights, lineText } from "./words.ts";

type Rows = Pick<State, "stops">;
type Network = Pick<State, "stops" | "lines">;
type Opened = Pick<State, "stops" | "lines" | "open">;

//
// Shared steps
//

/** The stop of `line` on `date` that is called `name`. */
function stopAt(
  s: PatternState<Rows>,
  line: number,
  date: string,
  name: string,
): Stop | undefined {
  return s.stops.find((stop) =>
    stop.line === line && stop.date === date && stop.name === name
  );
}

/** Where a new stop goes on its line, and where its name has room. */
function placeOn(
  s: PatternState<Network>,
  number: number,
  date: string,
): { level: number; side: Side } {
  const line = s.lines.find((row) => row.number === number);
  if (line === undefined || !isDate(date)) {
    throw new Error("A stop needs a line and a day that exists.");
  }
  const names = s.stops.filter((stop) => stop.line === number)
    .map((stop) => ({ date: stop.date, side: stop.side }));
  return { level: line.level, side: freeSide(date, names) };
}

/** The stops of other lines at the same interchange as `stop`. */
function partners(s: PatternState<Rows>, stop: Stop): Stop[] {
  return s.stops.filter((other) =>
    other.date === stop.date && other.line !== stop.line &&
    (other.shared === stop.line || stop.shared === other.line)
  );
}

/** Moves a stop to a day that exists. An interchange moves as one. */
function moveTo(s: PatternState<Network>, stop: Stop, date: string): void {
  const together = partners(s, stop);
  for (const other of together) other.date = date;
  stop.date = date;
}

//
// Looking
//
// These handlers touch nothing but the state of their tab, so the browser runs
// them itself. An event brings what they need from the network, such as `year`.
//

const LAST_MONTH = 23;

/** Chooses a line, or lets go of the chosen one. */
export const chooseLine = handler<
  { line: number },
  Pick<State, "chosen" | "tool" | "look">
>(({ line }, s) => {
  s.chosen = s.chosen === line ? 0 : line;
  s.look = lights(s.chosen);
  s.tool = "none";
});

/**
 * Opens a stop, or closes it when it is open. The event brings what it needs to
 * know of the stop, so that the browser can draw the ring at once.
 */
export const openStop = handler<
  { stop: Stop; line: number; spot: string; year: number },
  Pick<
    State,
    "open" | "chosen" | "tool" | "look" | "ring" | "zoom" | "month" | "view"
  >
>(({ stop, line, spot, year }, s) => {
  s.tool = "none";
  if (s.chosen !== 0) {
    s.chosen = line;
    s.look = lights(line);
  }
  const opens = s.open !== stop;
  s.ring = opens ? ringStyle(spot, year) : "display:none";
  s.open = opens ? stop : undefined;
  // A list outside the map can open a stop that is not in view.
  if (opens && s.zoom !== "year") {
    s.month = Math.max(0, Math.min(LAST_MONTH, monthOn(spot, year)));
    s.view = viewOf(s.zoom, s.month, year);
  }
});

export const closeStop = handler<void, Pick<State, "open" | "tool" | "ring">>(
  (_, s) => {
    s.open = undefined;
    s.ring = "display:none";
    s.tool = "none";
  },
);

/** Shows a year, a season or a month, from `month` on. */
export const setZoom = handler<
  { size: string; month: number; year: number },
  Pick<State, "zoom" | "month" | "view">
>(({ size, month, year }, s) => {
  s.zoom = size === "month" ? "month" : size === "season" ? "season" : "year";
  s.month = Math.max(0, Math.min(LAST_MONTH, month));
  s.view = viewOf(s.zoom, s.month, year);
});

/** Moves the view by its own width, forward or back. */
export const pan = handler<
  { steps: number; year: number },
  Pick<State, "zoom" | "month" | "view">
>(({ steps, year }, s) => {
  const month = firstMonth(s.zoom, s.month) + steps * monthsIn(s.zoom);
  s.month = Math.max(0, Math.min(LAST_MONTH, month));
  s.view = viewOf(s.zoom, s.month, year);
});

export const setTool = handler<
  { tool: Tool },
  Pick<State, "tool">
>(({ tool }, s) => {
  s.tool = s.tool === tool ? "none" : tool;
});

//
// Changing the open stop
//

export const renameStop = handler<{ value: string }, Opened>(
  ({ value }, s) => {
    const stop = s.open;
    if (stop === undefined || !s.stops.includes(stop)) return;
    if (value.trim() !== "") stop.name = value.trim();
  },
);

export const setNote = handler<{ value: string }, Opened>(({ value }, s) => {
  const stop = s.open;
  if (stop !== undefined && s.stops.includes(stop)) stop.note = value.trim();
});

export const setDate = handler<
  { value: string },
  Opened & Pick<State, "ring">
>(({ value }, s) => {
  const stop = s.open;
  if (stop === undefined || !s.stops.includes(stop) || !isDate(value)) return;
  moveTo(s, stop, value);
  s.ring = "display:none";
});

/** Shows where the open stop can be dropped. */
export const lift = handler<
  { year: number },
  Pick<State, "lifted" | "columns" | "zoom" | "month">
>(({ year }, s) => {
  s.lifted = true;
  s.columns = `${columnsStyle(s.zoom, s.month, year)};z-index:8`;
});

export const letGo = handler<void, Pick<State, "lifted" | "columns">>(
  (_, s) => {
    s.lifted = false;
    s.columns = "display:none";
  },
);

/** Drops the open stop on one of the days, weeks or months in view. */
export const dropOn = handler<
  { column: number },
  Opened & Pick<State, "ring" | "zoom" | "month" | "year">
>(({ column }, s) => {
  const stop = s.open;
  if (stop === undefined || !s.stops.includes(stop)) return;
  const date = droppedOn(stop.date, column, s.zoom, s.month, s.year);
  if (date === "" || date === stop.date) return;
  moveTo(s, stop, date);
  s.ring = "display:none";
});

/** Moves the name of the open stop to the next place around it. */
export const turnName = handler<void, Opened>((_, s) => {
  const stop = s.open;
  if (stop !== undefined && s.stops.includes(stop)) {
    stop.side = nextSide(stop.side);
  }
});

export const toggleClosed = handler<void, Opened>((_, s) => {
  const stop = s.open;
  if (stop === undefined || !s.stops.includes(stop)) return;
  stop.closed = stop.closed === undefined ? "" : undefined;
});

export const setClosed = handler<{ value: string }, Opened>(
  ({ value }, s) => {
    const stop = s.open;
    if (stop !== undefined && s.stops.includes(stop)) {
      stop.closed = value.trim();
    }
  },
);

/** Makes the open stop an interchange with another line, or an ordinary stop. */
export const share = handler<
  { line: number },
  Opened & Pick<State, "ring">
>(({ line }, s) => {
  s.ring = "display:none";
  const stop = s.open;
  if (stop === undefined || !s.stops.includes(stop) || line === stop.line) {
    return;
  }
  const home = s.lines.find((row) => row.number === stop.line)?.level ?? 0;
  if (stop.shared === line) {
    stop.shared = undefined;
    stop.meets = "none";
    stop.level = home;
    stop.side = "above";
    return;
  }
  // Another tab can remove a line that this one still shows.
  const target = s.lines.find((row) => row.number === line);
  if (target === undefined) return;
  if (!s.stops.some((x) => x.line === line && x.date === stop.date)) {
    const level = target.level;
    s.stops.push({
      line,
      date: stop.date,
      name: stop.name,
      note: "",
      level,
      // The name stands on the side the other line does not come from.
      side: home > level ? "high" : "low",
      meets: "none",
    });
  }
  const there = s.stops.find((other) =>
    other.line === line && other.date === stop.date
  );
  if (there === undefined) return;
  stop.shared = line;
  // The line stops on the near side of the one it meets.
  const under = home > there.level;
  stop.meets = under ? "above" : "below";
  stop.level = there.level + (under ? 1 : -1);
  if (there.name === stop.name) stop.side = "none";
});

/** Takes the open stop off the map, and keeps what is needed to undo it. */
export const removeStop = handler<
  void,
  Opened & Pick<State, "removed" | "removedPhoto" | "photos">
>((_, s) => {
  const stop = s.open;
  if (stop === undefined || !s.stops.includes(stop)) return;
  const line = stop.line;
  const photo = s.photos.find((entry) => entry.stop === stop);
  const joined = s.stops.filter((other) =>
    other.date === stop.date && other.shared === line
  );
  s.removed = {
    line,
    date: stop.date,
    name: stop.name,
    note: stop.note,
    level: stop.level,
    side: stop.side,
    shared: stop.shared,
    meets: stop.meets,
    closed: stop.closed,
    picture: stop.picture,
    partners: joined.map((other) => ({ stop: other, meets: other.meets })),
  };
  s.removedPhoto = photo?.file;
  for (const other of joined) {
    other.shared = undefined;
    other.meets = "none";
  }
  if (photo !== undefined) s.photos.remove(photo);
  s.open = undefined;
  s.stops.remove(stop);
});

export const restoreStop = handler<
  void,
  Network & Pick<State, "photos" | "removed" | "removedPhoto">
>((_, s) => {
  const copy = s.removed;
  if (copy === undefined) return;
  if (!s.lines.some((row) => row.number === copy.line)) {
    throw new Error("The line of this stop is not on the map any more.");
  }
  s.stops.push({
    line: copy.line,
    date: copy.date,
    name: copy.name,
    note: copy.note,
    level: copy.level,
    side: copy.side,
    shared: copy.shared,
    meets: copy.meets,
    closed: copy.closed,
    picture: copy.picture,
  });
  const stop = stopAt(s, copy.line, copy.date, copy.name);
  if (stop !== undefined && s.removedPhoto !== undefined) {
    s.photos.push({ stop, file: s.removedPhoto });
  }
  for (const { stop: other, meets } of copy.partners) {
    // A partner can have been removed, moved or joined to another line since.
    if (
      s.stops.includes(other) && other.date === copy.date &&
      other.shared === undefined
    ) {
      other.shared = copy.line;
      other.meets = meets;
    }
  }
  s.removed = undefined;
  s.removedPhoto = undefined;
});

export const addPhoto = handler<
  { files: { name: string; file: BlobRef }[] },
  Opened & Pick<State, "photos">
>(({ files }, s) => {
  const stop = s.open;
  const image = files.find((entry) => entry.file.type.startsWith("image/"));
  if (stop === undefined || !s.stops.includes(stop)) return;
  if (image === undefined) throw new Error("Choose a picture.");
  const old = s.photos.find((photo) => photo.stop === stop);
  if (old !== undefined) s.photos.remove(old);
  s.photos.push({ stop, file: image.file });
});

export const removePhoto = handler<void, Pick<State, "open" | "photos">>(
  (_, s) => {
    const stop = s.open;
    if (stop === undefined) return;
    const old = s.photos.find((photo) => photo.stop === stop);
    if (old !== undefined) s.photos.remove(old);
  },
);

//
// Changing lines
//

export const renameLine = handler<
  { value: string },
  Pick<State, "lines" | "chosen">
>(({ value }, s) => {
  const line = s.lines.find((row) => row.number === s.chosen);
  if (line !== undefined && value.trim() !== "") line.name = value.trim();
});

export const recolor = handler<
  { color: string },
  Pick<State, "lines" | "chosen">
>(({ color }, s) => {
  const line = s.lines.find((row) => row.number === s.chosen);
  if (line !== undefined) line.color = colorNamed(color);
});

/** Ends the chosen line at its last stop, or lets it run on. */
export const toggleEnd = handler<void, Pick<State, "lines" | "chosen">>(
  (_, s) => {
    const line = s.lines.find((row) => row.number === s.chosen);
    if (line !== undefined) line.ended = !line.ended;
  },
);

export const setNewLine = handler<{ value: string }, Pick<State, "newLine">>(
  ({ value }, s) => {
    s.newLine = value;
  },
);

/** The first free color, and a level below the other lines. */
function freeTrack(
  s: PatternState<Pick<State, "lines">>,
): { color: Color; level: number } {
  const colors = s.lines.map((line) => line.color);
  const levels = s.lines.map((line) => line.level);
  return {
    color: palette().find((color) => !colors.includes(color)) ?? "slate",
    level: levels.reduce((most, level) => Math.max(most, level), -2) + 7,
  };
}

/** The highest number a line can have. */
const MOST_LINES = 12;

/** Starts a line called `newLine` under the number `free`, and chooses it. */
export const addLine = handler<
  { number: number },
  Pick<State, "lines" | "free" | "newLine" | "chosen" | "look">
>(({ number }, s) => {
  s.chosen = number;
  s.look = lights(number);
  if (s.newLine.trim() === "") throw new Error("Give the line a name.");
  if (number !== s.free) throw new Error("Another line has this number.");
  if (number > MOST_LINES) throw new Error("This map has all its lines.");
  const { color, level } = freeTrack(s);
  s.lines.push({
    number,
    name: s.newLine.trim(),
    color,
    level,
    earlier: false,
    ended: false,
  });
  s.newLine = "";
  s.free = number + 1;
});

export const removeLine = handler<
  void,
  Pick<State, "lines" | "stops" | "free" | "chosen" | "look">
>((_, s) => {
  const line = s.lines.find((row) => row.number === s.chosen);
  if (line === undefined || s.stops.some((x) => x.line === line.number)) return;
  if (line.number === s.free - 1) s.free = line.number;
  s.lines.remove(line);
  s.chosen = 0;
  s.look = "";
});

export const setNewName = handler<{ value: string }, Pick<State, "newName">>(
  ({ value }, s) => {
    s.newName = value;
  },
);

export const setNewDate = handler<{ value: string }, Pick<State, "newDate">>(
  ({ value }, s) => {
    s.newDate = value;
  },
);

/** Adds the drafted stop to the chosen line. */
export const addStop = handler<
  void,
  Network & Pick<State, "chosen" | "newName" | "newDate">
>((_, s) => {
  const line = s.chosen;
  const date = s.newDate;
  const name = s.newName.trim();
  if (name === "") throw new Error("Give the stop a name.");
  const { level, side } = placeOn(s, line, date);
  s.stops.push({
    line,
    date,
    name,
    note: "",
    level,
    side,
    meets: "none",
  });
  s.newName = "";
  s.newDate = "";
});

//
// Reading a calendar
//

export const setPasted = handler<{ value: string }, Pick<State, "pasted">>(
  ({ value }, s) => {
    s.pasted = value;
  },
);

/** The words of `text` in lower case, with one space around each. */
function words(text: string): string {
  return ` ${text.toLowerCase().replace(/[\s.,;:!?()"'’–—-]+/g, " ").trim()} `;
}

/** Finds the events in the pasted text and guesses a line for each. */
export const readPasted = handler<
  void,
  Pick<
    State,
    "pasted" | "found" | "unread" | "lines" | "stops" | "year" | "chosen"
  >
>((_, s) => {
  const reading = readCalendar(s.pasted, s.year);
  const chosen = s.chosen;
  for (const old of s.found) s.found.remove(old);
  for (const event of reading.events) {
    const text = words(`${event.name} ${event.note}`);
    const named = s.lines.find((line) => text.includes(words(line.name)))
      ?.number;
    const line = named ?? chosen;
    s.found.push({
      date: event.date,
      name: event.name,
      note: event.note,
      line,
      taken: !s.stops.some((stop) =>
        stop.line === line && stop.date === event.date &&
        stop.name === event.name
      ),
    });
  }
  // What was not understood stays in the box to be corrected.
  s.unread = reading.unread.join("\n");
  s.pasted = reading.unread.join("\n");
});

export const toggleFound = handler<{ found: Found }, Pick<State, "found">>(
  ({ found }, s) => {
    if (s.found.includes(found)) found.taken = !found.taken;
  },
);

/** Puts a found stop on the next line, after the last one on a new line. */
export const nextLine = handler<
  { found: Found },
  Pick<State, "found" | "lines">
>(({ found }, s) => {
  if (!s.found.includes(found)) return;
  const numbers = s.lines.map((line) => line.number).toSorted((a, b) => a - b);
  found.line = numbers.find((number) => number > found.line) ?? 0;
});

export const allOn = handler<{ line: number }, Pick<State, "found">>(
  ({ line }, s) => {
    for (const found of s.found) found.line = line;
  },
);

/** Puts the found stops on the map. */
export const takeFound = handler<
  void,
  Network & Pick<State, "found" | "free" | "newLine" | "chosen" | "look">
>((_, s) => {
  s.chosen = 0;
  s.look = "";
  const number = s.free;
  const taken = s.found.filter((found) => found.taken);
  if (taken.length === 0) return;
  const { color, level } = freeTrack(s);
  if (taken.some((found) => found.line === 0)) {
    if (number > MOST_LINES) throw new Error("This map has all its lines.");
    s.free = number + 1;
    s.lines.push({
      number,
      name: s.newLine.trim() === "" ? "New line" : s.newLine.trim(),
      color,
      level,
      earlier: false,
      ended: false,
    });
  }
  const homes = s.lines.map((row) => ({
    number: row.number,
    level: row.level,
  }));
  for (const [index, found] of taken.entries()) {
    const home = found.line === 0 ? number : found.line;
    const track = homes.find((row) => row.number === home);
    if (track === undefined) {
      throw new Error(
        "The line of one of these stops is not on the map any more. Choose another.",
      );
    }
    s.stops.push({
      line: home,
      date: found.date,
      name: found.name,
      note: found.note,
      level: track.level,
      // Begins with a side that is clear of the number of a new line.
      side: sideInTurn(index + 2),
      meets: "none",
    });
  }
  s.newLine = "";
  for (const old of s.found) s.found.remove(old);
});

export const forgetFound = handler<void, Pick<State, "found" | "unread">>(
  (_, s) => {
    for (const old of s.found) s.found.remove(old);
    s.unread = "";
  },
);

//
// Giving a line
//

/**
 * Writes down what a person gets with the chosen line, and shows it. A line is
 * not given without the name of who gives it.
 */
export const offerLine = handler<
  void,
  & Network
  & Pick<
    State,
    "chosen" | "year" | "owner" | "profile" | "letter" | "tool" | "recipient"
  >
>((_, s, { issuer }) => {
  s.tool = "give";
  // Whoever got another line does not get this one unasked.
  s.recipient = undefined;
  const line = s.lines.find((row) => row.number === s.chosen);
  if (line === undefined) return;
  const own = profileName(s.profile, issuer);
  const giver = own === "" ? s.owner : own;
  s.letter = giver === "" ? "" : lineText(line, s.stops, s.year, giver);
});

export const setRecipient = handler<
  { value: Principal },
  Pick<State, "recipient" | "giving" | "chosen">
>(({ value }, s) => {
  s.recipient = value;
  const begun = s.giving.find((row) => row.person === value);
  if (begun === undefined) s.giving.push({ line: s.chosen, person: value });
  else begun.line = s.chosen;
});

/** Keeps the line that the space control just made for its recipient. */
export const given = handler<
  {
    root: string;
    subjects: { role: string; subject: Principal }[];
    target?: InstanceRef<LinePage>;
  },
  Pick<State, "gifts" | "giving">
>(({ target, subjects }, s) => {
  const person = subjects.at(0)?.subject;
  const begun = s.giving.find((row) => row.person === person);
  if (target === undefined || begun === undefined) return;
  const line = begun.line;
  s.giving.remove(begun);
  if (s.gifts.some((gift) => gift.line === line)) return;
  s.gifts.push({ line, person, page: target });
});

/** The level of the only line of a new network. */
const FIRST_LEVEL = 12;

/** Begins a network from the text of a line that was given to its owner. */
export const startFrom = handler<
  void,
  Network & Pick<State, "start" | "started" | "free" | "year" | "owner">
>((_, s) => {
  if (s.started || s.start === "") return;
  s.started = true;
  const from = readTimetable(s.start);
  s.owner = from.giver;
  s.year = from.year;
  s.lines.push({
    number: from.number,
    name: from.name,
    color: from.color,
    level: FIRST_LEVEL,
    earlier: true,
    ended: false,
  });
  s.free = from.number + 1;
  for (const [index, stop] of from.stops.entries()) {
    s.stops.push({
      line: from.number,
      date: stop.date,
      name: stop.name,
      note: stop.note,
      level: FIRST_LEVEL,
      side: sideInTurn(index),
      meets: "none",
      closed: stop.closed,
    });
  }
});
