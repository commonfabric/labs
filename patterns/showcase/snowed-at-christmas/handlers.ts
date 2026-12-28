/** Everything a regular, a visitor or the station's keeper can do. */

import {
  type AdmitsSender,
  handler,
  type PatternState,
  type Principal,
  principalOf,
  type RequiresOwner,
} from "@commonfabric/pattern-language";

import {
  CHRISTMAS,
  FIRST,
  place,
  placeOfDay,
  WEEKS,
  weekYear,
  WINTER_ENDS,
  WINTER_STARTS,
} from "./calendar.ts";
import { colors, covers, figures } from "./chart.ts";
import { answers, seesWeek } from "./judge.ts";
import { type Kind, NO_WINTER } from "./schemas.ts";
import type { State } from "./state.ts";
import {
  average,
  COPIED,
  DOUBTERS,
  newSnows,
  newTemps,
  pasteProblem,
  readLines,
  winterAt,
  wintersIn,
} from "./station.ts";
import {
  christmasOf,
  claimWords,
  degrees,
  NO_NAME,
  sourceWords,
  winterOf,
} from "./words.ts";

/** Characters in a memory. */
const LONGEST_MEMORY = 280;

/** The name in the sender's own profile, or nothing without a profile. */
function profileName(
  s: PatternState<Pick<State, "profile">>,
  issuer: Principal,
): string {
  const record = s.profile?.profile;
  return record !== undefined &&
      principalOf(record.principal, "represents-principal") === issuer
    ? record.displayName.trim().slice(0, 40)
    : "";
}

/**
 * Signs the guest list with a year of birth, such as "1959". The name comes
 * from the person's own profile, and nobody types one.
 */
export const sign = handler<
  { message: string },
  Pick<State, "regulars" | "profile" | "name" | "born">
>(({ message }, s, { issuer }) => {
  const born = Number(message.trim());
  if (!Number.isInteger(born) || born < 1900 || born > 2026) {
    throw new Error("Write the year in which you were born.");
  }
  const name = profileName(s, issuer);
  const known = s.regulars.find((regular) => regular.who === issuer);
  s.name = name === "" ? NO_NAME : name;
  s.born = born;
  if (known === undefined) s.regulars.push({ who: issuer, name: s.name });
  else known.name = s.name;
});

/** What writing a memory reads and changes. */
type Writing = Pick<
  State,
  | "memories"
  | "strikes"
  | "shelves"
  | "name"
  | "born"
>;

/**
 * Refuses a memory that is not complete, and any memory of something that its
 * author has already written about. Otherwise returns the number of weeks in
 * the book. This check reads the memories and not `State.opened`, because a
 * person can undo the event that opened a week but not a memory that it opened.
 */
function accept(
  s: PatternState<Writing>,
  kind: Kind,
  start: number,
  week: number,
  warmth: number,
  snow: number,
  guess: number,
  text: string,
  issuer: Principal,
): number {
  const known = s.shelves.reduce((sum: number, shelf) => sum + shelf.weeks, 0);
  if (s.name === "") throw new Error("Sign the guest list first.");
  if (text === "" || text.length > LONGEST_MEMORY) {
    throw new Error("Write up to 280 characters.");
  }
  if (
    !Number.isInteger(start) || !Number.isInteger(week) || start < FIRST ||
    week < 0 || week >= WEEKS || place(start, week) >= known
  ) throw new Error("The station has no reading for this week.");
  if (
    s.memories.some((memory) =>
      memory.by === issuer && answers(memory, kind, start, week)
    )
  ) throw new Error("You have already written this down.");
  if (kind !== "week") {
    if (!Number.isInteger(guess) || guess < 0 || guess > 4) {
      throw new Error("Choose an answer.");
    }
  } else if (
    !Number.isInteger(warmth) || !Number.isInteger(snow) || warmth < -1 ||
    snow < -1 || warmth > 5 || snow > 5 || (warmth < 0 && snow < 0)
  ) throw new Error("Choose how warm it was, or how deep the snow was.");
  return known;
}

/** Whether three people have struck the reading of the week. */
function strikes(
  s: PatternState<Writing>,
  kind: Kind,
  start: number,
  week: number,
): boolean {
  return kind === "week" &&
    s.strikes.some((one) => one.start === start && one.week === week);
}

/** How many people have written about the same week or the same question. */
function memoriesOf(
  s: PatternState<Writing>,
  kind: Kind,
  start: number,
  week: number,
): number {
  return s.memories.filter((memory) =>
    memory.kind === kind &&
    (kind !== "week" || (memory.start === start && memory.week === week))
  ).length;
}

/** Writes down what the form in the sender's tab holds. */
export const remember = handler<
  { message: string },
  & Writing
  & Pick<State, "asking" | "start" | "week" | "warmth" | "snow" | "guess">
>(({ message }, s, { issuer }) => {
  const text = message.trim();
  const kind = s.asking ?? "week";
  const start = s.start;
  const week = s.week;
  const warmth = kind === "week" ? s.warmth ?? -1 : -1;
  const snow = kind === "week" ? s.snow ?? -1 : -1;
  const guess = kind === "week" ? -1 : s.guess ?? -1;
  const known = accept(s, kind, start, week, warmth, snow, guess, text, issuer);
  s.memories.push({
    by: issuer,
    name: s.name,
    source: sourceWords(
      s.name,
      (kind === "week" ? weekYear(start, week) : 2026) - s.born,
      claimWords(kind, warmth, snow, guess),
    ),
    kind,
    start,
    week,
    warmth,
    snow,
    guess,
    earlier: memoriesOf(s, kind, start, week),
    text,
    known,
    opened: false,
    struck: strikes(s, kind, start, week),
  });
  s.warmth = undefined;
  s.snow = undefined;
  s.guess = undefined;
});

/** Writes a memory down without the form. Use -1 for what is not known. */
export const tell = handler<
  {
    kind: Kind;
    start: number;
    week: number;
    warmth: number;
    snow: number;
    guess: number;
    text: string;
  },
  Writing
>((event, s, { issuer }) => {
  const text = event.text.trim();
  const kind = event.kind;
  const start = event.start;
  const week = event.week;
  const warmth = kind === "week" ? event.warmth : -1;
  const snow = kind === "week" ? event.snow : -1;
  const guess = kind === "week" ? -1 : event.guess;
  const known = accept(s, kind, start, week, warmth, snow, guess, text, issuer);
  s.memories.push({
    by: issuer,
    name: s.name,
    source: sourceWords(
      s.name,
      (kind === "week" ? weekYear(start, week) : 2026) - s.born,
      claimWords(kind, warmth, snow, guess),
    ),
    kind,
    start,
    week,
    warmth,
    snow,
    guess,
    earlier: memoriesOf(s, kind, start, week),
    text,
    known,
    opened: false,
    struck: strikes(s, kind, start, week),
  });
});

/**
 * Opens the weeks that the sender's own memory covers. This is a second event
 * for a reason. Anyone who may write can undo an event of their own, and the
 * undo of a `tell` would remove the memory. It no longer does after a later
 * event has changed the row, even if that event is undone as well.
 *
 * It also brings a new name from the sender's profile. `remember` does not,
 * because the server refuses an event while the profile is busy, and a refused
 * `remember` would lose the text.
 */
export const openBook = handler<
  { kind: Kind; start: number; week: number },
  Pick<
    State,
    | "memories"
    | "opened"
    | "christmases"
    | "winters"
    | "profile"
    | "regulars"
    | "name"
    | "born"
  >
>(({ kind, start, week }, s, { issuer }) => {
  const memory = s.memories.find((one) =>
    one.by === issuer && one.kind === kind &&
    (kind !== "week" || (one.start === start && one.week === week))
  );
  if (memory === undefined) {
    throw new Error("Write down what you remember first.");
  }
  memory.opened = true;
  if (kind === "week") s.opened = s.opened.concat([place(start, week)]);
  if (kind === "christmas") s.christmases = memory.known;
  if (kind === "winters") s.winters = memory.known;
  const name = profileName(s, issuer);
  if (name === "" || name === s.name) return;
  s.name = name;
  memory.name = name;
  memory.source = sourceWords(
    name,
    (kind === "week" ? weekYear(start, week) : 2026) - s.born,
    claimWords(kind, memory.warmth, memory.snow, memory.guess),
  );
  for (const one of s.regulars.filter((other) => other.who === issuer)) {
    one.name = name;
  }
});

/**
 * Says that the station was wrong in a week that the sender has opened. The
 * third person who says so strikes the reading.
 */
export const doubt = handler<
  { start: number; week: number },
  Pick<
    State,
    | "doubts"
    | "strikes"
    | "memories"
    | "name"
    | "opened"
    | "christmases"
    | "winters"
  >
>(({ start, week }, s, { issuer }) => {
  if (!seesWeek(s.opened, s.christmases, s.winters, start, week)) {
    throw new Error("Write down your own memory of this week first.");
  }
  const others = s.doubts.filter((other) =>
    other.start === start && other.week === week
  );
  if (others.some((other) => other.by === issuer)) return;
  s.doubts.push({ by: issuer, name: s.name, start, week });
  if (others.length !== DOUBTERS - 1) return;
  s.strikes.push({ start, week });
  for (
    const memory of s.memories.filter((one) =>
      one.kind === "week" && one.start === start && one.week === week
    )
  ) memory.struck = true;
});

/**
 * Copies lines from the station into the book. Each line continues the book
 * without a gap or corrects a week that is already in it. If one line does not
 * fit, none is copied.
 */
export const record = handler<
  RequiresOwner<{ text: string }>,
  Pick<
    State,
    | "book"
    | "totals"
    | "remarks"
    | "shelves"
    | "doubts"
    | "strikes"
    | "memories"
    | "paste"
  >
>(({ text }, s) => {
  const readings = readLines(text);
  const known = s.shelves.reduce((sum: number, shelf) => sum + shelf.weeks, 0);
  if (pasteProblem(readings, known) !== "") {
    throw new Error("These lines do not continue the book.");
  }
  for (const start of wintersIn(readings)) {
    const own = readings.filter((reading) => winterAt(reading.at) === start);
    const page = s.book.find((other) => other.start === start);
    const temps = newTemps(page?.temps ?? [], own);
    const snows = newSnows(page?.snows ?? [], own);
    const weeks = temps.length;
    const cover = covers(start, weeks);
    const drawn = colors(temps);
    const darks = figures(temps, true);
    const lights = figures(temps, false);
    const christmas = snows.at(CHRISTMAS) ?? -1;
    const winter = weeks > WINTER_ENDS
      ? average(temps.slice(WINTER_STARTS, WINTER_ENDS + 1))
      : NO_WINTER;
    if (page === undefined) {
      s.book.push({
        start,
        temps,
        snows,
        colors: drawn,
        darks,
        lights,
        christmas,
        winter,
      });
      s.shelves.push({ start, weeks, cover });
    } else {
      page.temps = temps;
      page.snows = snows;
      page.colors = drawn;
      page.darks = darks;
      page.lights = lights;
      page.christmas = christmas;
      page.winter = winter;
      const shelf = s.shelves.find((other) => other.start === start);
      if (shelf !== undefined) {
        shelf.weeks = weeks;
        shelf.cover = cover;
      }
    }
    for (const one of own.filter((reading) => reading.remark !== "")) {
      s.remarks.push({ start, week: one.at % WEEKS, text: one.remark });
    }
  }
  // A corrected reading counts again.
  const corrected = readings.map((reading) => reading.at);
  for (
    const old of s.strikes.filter((one) =>
      corrected.includes(place(one.start, one.week))
    )
  ) s.strikes.remove(old);
  for (
    const old of s.doubts.filter((one) =>
      corrected.includes(place(one.start, one.week))
    )
  ) s.doubts.remove(old);
  for (
    const old of s.memories.filter((one) =>
      one.struck && corrected.includes(place(one.start, one.week))
    )
  ) old.struck = false;
  const christmases = s.book.filter((page) => page.christmas >= 0).length;
  const snowy = s.book.filter((page) => page.christmas >= 1).length;
  const winters = s.book.filter((page) => page.winter < NO_WINTER)
    .map((page) => page.winter);
  const early = average(winters.slice(0, 30));
  const late = average(winters.slice(-30));
  for (const old of s.totals.filter((one) => one.christmases >= 0)) {
    s.totals.remove(old);
  }
  s.totals.push({
    christmases,
    white: `${snowy} of ${christmases}`,
    warming: `${degrees(late - early)} colder`,
    averages: `The first thirty winters averaged ${
      degrees(early)
    }, the last thirty ${degrees(late)}.`,
    often: christmasOf(snowy, christmases),
    colder: winterOf(late - early),
  });
  if (s.paste !== "") s.paste = COPIED;
});

/** Holds measurements in the keeper's tab until they are copied. */
export const hold = handler<{ value: string }, Pick<State, "paste">>(
  ({ value }, s) => {
    s.paste = value;
  },
);

// ---------------------------------------------------------------------------
// One tab
// ---------------------------------------------------------------------------

type Place = Pick<State, "start" | "week" | "warmth" | "snow" | "asking">;

/** Brings a week into view. */
export const look = handler<
  AdmitsSender<{ start: number; week: number }>,
  Place
>(({ start, week }, s) => {
  s.start = start;
  s.week = week;
  s.warmth = undefined;
  s.snow = undefined;
  s.asking = "week";
});

/** Brings what a memory is about into view. */
export const visit = handler<
  AdmitsSender<{ kind: Kind; start: number; week: number }>,
  Place & Pick<State, "guess">
>(({ kind, start, week }, s) => {
  s.start = start;
  s.week = week;
  s.warmth = undefined;
  s.snow = undefined;
  s.guess = undefined;
  s.asking = kind;
});

/** Moves the view by some weeks, within the weeks in the book. */
export const step = handler<
  AdmitsSender<{ by: number; known: number }>,
  Place
>(({ by, known }, s) => {
  const at = place(s.start, s.week) + by;
  if (at < 0 || at >= known) return;
  s.start = winterAt(at);
  s.week = at % WEEKS;
  s.warmth = undefined;
  s.snow = undefined;
  s.asking = "week";
});

/** Brings the week that holds a date into view. */
export const chooseDay = handler<
  AdmitsSender<{ value: string }>,
  Place & Pick<State, "shelves">
>(({ value }, s) => {
  const at = placeOfDay(value);
  const known = s.shelves.reduce((sum: number, shelf) => sum + shelf.weeks, 0);
  // A browser also sends the unfinished years while someone is typing.
  if (at < 0 || at >= known) return;
  s.start = winterAt(at);
  s.week = at % WEEKS;
  s.warmth = undefined;
  s.snow = undefined;
});

/** Shows larger cells with numbers, or the entire chart again. */
export const zoom = handler<AdmitsSender<void>, Pick<State, "closer">>(
  (_, s) => {
    s.closer = !s.closer;
  },
);

/** Changes what the form asks about. */
export const ask = handler<
  AdmitsSender<{ kind: Kind }>,
  Pick<State, "asking" | "guess">
>(({ kind }, s) => {
  s.asking = kind;
  s.guess = undefined;
});

/** Chooses how warm it was. Choosing the same answer again removes it. */
export const pickWarmth = handler<
  AdmitsSender<{ step: number }>,
  Pick<State, "warmth">
>(({ step }, s) => {
  s.warmth = s.warmth === step ? undefined : step;
});

/** Chooses how deep the snow was. The same answer again removes it. */
export const pickSnow = handler<
  AdmitsSender<{ step: number }>,
  Pick<State, "snow">
>(({ step }, s) => {
  s.snow = s.snow === step ? undefined : step;
});

/** Chooses the answer about all Christmases or all winters. */
export const pickGuess = handler<
  AdmitsSender<{ step: number }>,
  Pick<State, "guess">
>(({ step }, s) => {
  s.guess = step;
});

/** Shows the memories of one person, or of everyone. */
export const choosePerson = handler<
  AdmitsSender<{ who: Principal }>,
  Pick<State, "person">
>(({ who }, s) => {
  s.person = s.person === who ? undefined : who;
});

/** Runs after the owner let everyone in. The shell has done the work. */
export const invited = handler<
  RequiresOwner<{ role: string; subject: string }>,
  Pick<State, "invited">
>((_, s) => {
  s.invited = true;
});
