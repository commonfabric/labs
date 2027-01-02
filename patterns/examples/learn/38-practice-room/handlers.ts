/** The state of the practice room and everything that changes it. */

import {
  type Default,
  handler,
  type PatternState,
  type PerSession,
} from "@commonfabric/pattern-language";

import type { People } from "../people.ts";
import { FASTEST, type Piece, type Practice, SLOWEST } from "./practice.ts";

export interface State extends People {
  pieces: Default<Piece[], [
    { title: "Minuet in G, Petzold"; beats: 3; start: 72; goal: 116 },
    { title: "Prelude in C, Bach"; beats: 4; start: 48; goal: 69 },
    { title: "Gymnopédie No. 1, Satie"; beats: 3; start: 54; goal: 72 },
  ]>;
  log: Default<Practice[], []>;

  /** What this tab practices, and how fast. */
  chosen: PerSession<Piece | undefined>;
  tempo: PerSession<number | undefined>;

  /** The entry that this tab is about to add to the log, and its piece. */
  entryFor: PerSession<Piece | undefined>;
  seconds: PerSession<Default<number, 0>>;
  minutes: PerSession<Default<string, "">>;
  note: PerSession<Default<string, "">>;

  /** The form for another piece. */
  adding: PerSession<Default<boolean, false>>;
  newTitle: PerSession<Default<string, "">>;
  newGoal: PerSession<Default<string, "">>;
  newBeats: PerSession<Default<string, "4">>;
}

export const choose = handler<{ piece: Piece }, State>(({ piece }, s) => {
  s.chosen = piece;
  s.tempo = undefined;
});

/**
 * Begins a new entry if the one in the form is for another piece. Otherwise a
 * note on one piece would be saved with the next one that somebody chooses.
 */
function beginEntry(s: PatternState<State>): void {
  const piece = s.chosen ?? s.pieces.at(0);
  if (s.entryFor === piece) return;
  s.entryFor = piece;
  s.seconds = 0;
  s.minutes = "";
  s.note = "";
}

/** The nearest tempo that the metronome can play. */
function inRange(tempo: number): number {
  if (Number.isNaN(tempo)) throw new Error("That is not a tempo.");
  return Math.max(SLOWEST, Math.min(FASTEST, Math.round(tempo)));
}

export const setTempo = handler<{ tempo: number }, State>(({ tempo }, s) => {
  s.tempo = inRange(tempo);
});

export const slide = handler<{ value: string }, State>(({ value }, s) => {
  s.tempo = inRange(Number(value));
});

/**
 * Makes the metronome faster, or slower with a negative `by`. The event holds
 * the change and not the new tempo, so that two quick presses count as two.
 * `from` is the tempo on the page, for a tab that has not chosen one yet.
 */
export const step = handler<{ from: number; by: number }, State>(
  ({ from, by }, s) => {
    s.tempo = inRange((s.tempo ?? from) + by);
  },
);

/**
 * Takes the time from the frame. What a frame sends is input like any other, so
 * the handler checks it.
 */
export const stopped = handler<{ seconds: number }, State>(({ seconds }, s) => {
  if (!(seconds >= 0 && seconds <= 6 * 3600)) {
    throw new Error("That is not the length of a practice.");
  }
  beginEntry(s);
  s.seconds = s.seconds + seconds;
  s.minutes = `${Math.max(1, Math.round(s.seconds / 60))}`;
});

export const typeMinutes = handler<{ value: string }, State>(({ value }, s) => {
  beginEntry(s);
  s.minutes = value;
});

export const typeNote = handler<{ value: string }, State>(({ value }, s) => {
  beginEntry(s);
  s.note = value;
});

/** The minutes in a text, or 0 if it has no number from 1 to 600. */
function minutesIn(text: string): number {
  const minutes = Math.round(Number(text));
  return minutes >= 1 && minutes <= 600 ? minutes : 0;
}

/**
 * Empties the form after a press on "Save practice". If `save` did this, it would
 * come from the server, so late that it meets what the person types next. This
 * handler changes only what belongs to the tab, so it runs in the browser at once.
 */
export const clearEntry = handler<void, State>((_, s) => {
  // A press with an empty form leaves the entry of another piece as it is.
  if (s.entryFor !== (s.chosen ?? s.pieces.at(0))) return;
  // `save` refuses such an entry, and then the form stays.
  if (minutesIn(s.minutes) === 0) return;
  s.seconds = 0;
  s.minutes = "";
  s.note = "";
});

/**
 * The button sends no minutes and no note, and the handler takes them from `s`.
 * What the page shows can lack the last letter if somebody presses right after
 * typing it.
 */
export const save = handler<
  { piece: Piece; tempo: number; minutes?: string; note?: string },
  State
>(
  (e, s, { issuer, utcDay }) => {
    // The second of two quick presses finds the form empty.
    const own = s.entryFor === e.piece;
    const typed = e.minutes ?? (own ? s.minutes : "");
    const note = (e.note ?? (own ? s.note : "")).trim();
    if (typed === "" && note === "") return;
    const me = s.people.find((p) => p.principal === issuer);
    if (me === undefined) throw new Error("Join the room first.");
    const minutes = minutesIn(typed);
    if (minutes === 0) {
      throw new Error("Enter how many minutes you practiced, such as 15.");
    }
    // The page reads the whole log, and it does not open if that is too much work.
    // These are four entries a day for four years.
    if (s.log.length >= 6000) throw new Error("The log is full.");
    const { piece } = e;
    const tempo = inRange(e.tempo);
    // Days are UTC days: late in the evening in America, it is already tomorrow.
    s.log.push({ piece, by: me, minutes, tempo, note, day: utcDay });
  },
);

export const forget = handler<{ entry: Practice }, State>(
  ({ entry }, s, { issuer }) => {
    if (entry.by.principal !== issuer) {
      throw new Error("Only the person who practiced can remove this.");
    }
    s.log.remove(entry);
  },
);

export const openForm = handler<void, State>((_, s) => {
  s.adding = true;
});

export const closeForm = handler<void, State>((_, s) => {
  s.adding = false;
});

export const typeTitle = handler<{ value: string }, State>(({ value }, s) => {
  s.newTitle = value;
});

export const typeGoal = handler<{ value: string }, State>(({ value }, s) => {
  s.newGoal = value;
});

export const pickBeats = handler<{ value: string }, State>(({ value }, s) => {
  s.newBeats = value;
});

/** The tempo in a text, or 0 if it has none that the metronome can play. */
function goalIn(text: string): number {
  const goal = Math.round(Number(text));
  return goal >= SLOWEST && goal <= FASTEST ? goal : 0;
}

export const clearPiece = handler<void, State>((_, s) => {
  if (s.newTitle.trim() === "" || goalIn(s.newGoal) === 0) return;
  s.adding = false;
  s.newTitle = "";
  s.newGoal = "";
});

export const addPiece = handler<{ start: number }, State>((e, s) => {
  const title = s.newTitle.trim();
  const goal = goalIn(s.newGoal);
  if (title === "") throw new Error("Enter the title of the piece.");
  if (goal === 0) {
    throw new Error("Enter a goal from 30 to 240 beats in a minute.");
  }
  const beats = Number(s.newBeats);
  if (![2, 3, 4, 6].includes(beats)) {
    throw new Error("Choose 2, 3, 4 or 6 beats in a bar.");
  }
  s.pieces.push({
    title,
    beats,
    start: Math.min(inRange(e.start), goal),
    goal,
  });
});
