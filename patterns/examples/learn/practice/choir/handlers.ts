/** Every way to change what the page stores. An owner of the space leads. */

import {
  handler,
  type PatternState,
  type RequiresOwner,
} from "@commonfabric/pattern-language";

import {
  dayOf,
  isOver,
  type Rehearsal,
  type Song,
  type State,
  type Voice,
} from "./choir.ts";

/**
 * Gives the rehearsals of a new page the days that the page shows for them.
 * Until the first answer or plan they move along with the calendar, so a page
 * that nobody has used yet does not begin with old rehearsals.
 */
function pinDays(s: PatternState<State>, utcDay: number) {
  for (const rehearsal of s.rehearsals) {
    if (rehearsal.day === undefined) rehearsal.day = dayOf(rehearsal, utcDay);
  }
}

/** The event names nobody, so a person can only choose for themselves. */
export const chooseVoice = handler<{ voice: Voice }, State>(
  ({ voice }, s, { issuer }) => {
    if (!s.people.some((p) => p.principal === issuer)) {
      throw new Error("Join the choir first.");
    }
    const mine = s.singers.find((singer) => singer.by === issuer);
    if (mine === undefined) s.singers.push({ by: issuer, voice });
    else mine.voice = voice;
  },
);

export const answer = handler<
  { rehearsal: Rehearsal; coming: boolean },
  State
>(({ rehearsal, coming }, s, { issuer, utcDay }) => {
  if (!s.singers.some((singer) => singer.by === issuer)) {
    throw new Error("Choose your voice first.");
  }
  if (rehearsal.cancelled === true) {
    throw new Error("This rehearsal is cancelled.");
  }
  pinDays(s, utcDay);
  if (isOver(dayOf(rehearsal, utcDay), utcDay)) {
    throw new Error("This rehearsal is over.");
  }
  // Nobody sees the answers for old rehearsals, and with them the page would get
  // slower each year.
  const over = s.rehearsals.filter((r) => isOver(dayOf(r, utcDay), utcDay))
    .map((r) => r.number);
  for (const old of s.answers.filter((a) => over.includes(a.rehearsal))) {
    s.answers.remove(old);
  }
  const number = rehearsal.number;
  const mine = s.answers.find((a) => a.rehearsal === number && a.by === issuer);
  if (mine === undefined) {
    s.answers.push({ rehearsal: number, by: issuer, coming });
  } else {
    mine.coming = coming;
  }
});

/**
 * Takes what the person has written before into the draft. This does not open the
 * field, which is for `openNote`. An event that has read a private value may
 * change only what nobody else can read, and `editing` has no such limit. If one
 * handler did both, the server would refuse the event with "policy".
 */
export const loadNote = handler<{ song: Song }, State>(({ song }, s) => {
  const number = song.number;
  s.draft = s.notes.find((note) => note.song === number)?.text ?? "";
});

export const openNote = handler<{ song: Song }, State>(({ song }, s) => {
  s.editing = song.number;
});

export const writeNote = handler<{ detail: { value: string } }, State>(
  ({ detail }, s) => {
    s.draft = detail.value;
  },
);

/**
 * Stores the draft. An empty one removes the note. For the reason above, this
 * changes nothing but the notes, and `closeNote` closes the field.
 */
export const saveNote = handler<{ song: Song }, State>(({ song }, s) => {
  const number = song.number;
  const text = s.draft.trim().slice(0, 2000);
  const old = s.notes.find((note) => note.song === number);
  if (old === undefined) {
    if (text !== "") s.notes.push({ song: number, text });
  } else if (text === "") {
    s.notes.remove(old);
  } else {
    old.text = text;
  }
});

export const closeNote = handler<void, State>((_, s) => {
  s.editing = 0;
});

type Typed = { value: string };

export const typeDay = handler<Typed, State>(({ value }, s) => {
  // While somebody types, a date field sends "" whenever the day does not exist
  // yet. Storing that would empty the field under their hands.
  if (value !== "") s.day = value;
});
export const typeTime = handler<Typed, State>(({ value }, s) => {
  if (value !== "") s.time = value;
});
export const typePlace = handler<Typed, State>(({ value }, s) => {
  s.place = value;
});
export const typeTitle = handler<Typed, State>(({ value }, s) => {
  s.title = value;
});

/** Adds a voice to the next song, or takes it out. */
export const toggleVoice = handler<{ letter: string }, State>(
  ({ letter }, s) => {
    s.voices = s.voices.includes(letter)
      ? s.voices.replace(letter, "")
      : s.voices + letter;
  },
);

/** The chosen day, or undefined if it is over or too far away. */
function dayFrom(text: string, utcDay: number): number | undefined {
  if (text === "") return undefined;
  const day = new Temporal.PlainDate(1970, 1, 1)
    .until(Temporal.PlainDate.from(text)).days;
  // A date field takes "27" as the year 27.
  return isOver(day, utcDay) || day > utcDay + 800 ? undefined : day;
}

export const addRehearsal = handler<RequiresOwner<void>, State>(
  (_, s, { utcDay }) => {
    // The second of two quick presses finds the form empty.
    if (s.day === "" && s.place === "") return;
    const day = dayFrom(s.day, utcDay);
    if (day === undefined) {
      throw new Error("Choose a day from today on, within two years.");
    }
    const place = s.place.trim().slice(0, 100);
    if (place === "") throw new Error("Where do you rehearse?");
    pinDays(s, utcDay);
    const last = s.rehearsals.reduce((most, r) => Math.max(most, r.number), 0);
    s.rehearsals.push({ number: last + 1, day, time: s.time, place });
  },
);

/**
 * Empties the form, unless `addRehearsal` refuses what is in it. This changes
 * only fields of the tab, so the browser runs it at once. The page sends
 * `utcDay`, because only the server has the one of a handler. See 11.
 */
export const clearRehearsal = handler<{ utcDay: number }, State>(
  ({ utcDay }, s) => {
    if (dayFrom(s.day, utcDay) === undefined || s.place.trim() === "") return;
    s.day = "";
    s.place = "";
  },
);

/** It stays on the page, so that everybody learns of it. */
export const setCancelled = handler<
  RequiresOwner<{ rehearsal: Rehearsal; cancelled: boolean }>,
  State
>(({ rehearsal, cancelled }, s, { utcDay }) => {
  pinDays(s, utcDay);
  rehearsal.cancelled = cancelled;
});

/** Puts a song on a rehearsal, or takes it off. */
export const plan = handler<
  RequiresOwner<{ rehearsal: Rehearsal; song: Song; on: boolean }>,
  State
>(({ rehearsal, song, on }, s, { utcDay }) => {
  pinDays(s, utcDay);
  const number = rehearsal.number;
  const which = song.number;
  const entry = s.planned.find((p) =>
    p.rehearsal === number && p.song === which
  );
  if (on && entry === undefined) {
    s.planned.push({ rehearsal: number, song: which });
  }
  if (!on && entry !== undefined) s.planned.remove(entry);
});

export const addSong = handler<RequiresOwner<void>, State>((_, s) => {
  const title = s.title.trim().slice(0, 100);
  if (title === "") return;
  const voices = ["S", "A", "T", "B"].filter((x) => s.voices.includes(x));
  if (voices.length === 0) throw new Error("Choose a voice for the song.");
  const last = s.songs.reduce((most, song) => Math.max(most, song.number), 0);
  s.songs.push({ number: last + 1, title, voices: voices.join("") });
});

export const clearSong = handler<void, State>((_, s) => {
  if (s.voices === "") return;
  s.title = "";
  s.voices = "SATB";
});

/** Nobody can remove a song, because others may have notes on it. */
export const setResting = handler<
  RequiresOwner<{ song: Song; resting: boolean }>,
  State
>(({ song, resting }) => {
  song.resting = resting;
});
