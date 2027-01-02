/** What the page stores, and what follows from it. Nothing here changes it. */

import type {
  Confidential,
  CurrentPrincipal,
  Default,
  PerSession,
  PerUser,
  Principal,
} from "@commonfabric/pattern-language";

import { nameOf, type People, type Person } from "../../people.ts";

export type Voice = "Soprano" | "Alto" | "Tenor" | "Bass";

/** A song is never removed, so its number stays its own. */
export interface Song {
  number: number;
  title: string;

  /** The first letters of its voices, such as "SA" for soprano and alto. */
  voices: string;

  /** The choir does not sing it at present. */
  resting?: boolean;
}

export interface Rehearsal {
  number: number;

  /** The day, counted from the start of 1970. */
  day?: number;

  /**
   * Starting rows cannot know today's date. They say 1 for the next Thursday,
   * which may be today, and 2 for the one after it. `pinDays()` turns this into
   * a day.
   */
  week?: number;
  time: string;
  place: string;
  cancelled?: boolean;
}

/** One song of one rehearsal. Starting rows cannot refer to other rows. */
export interface Planned {
  rehearsal: number;
  song: number;
}

export interface Singer {
  by: Principal;
  voice: Voice;
}

export interface Answer {
  rehearsal: number;
  by: Principal;
  coming: boolean;
}

export interface Note {
  /** The number of the song. */
  song: number;
  text: string;
}

/** Only the person who is acting when the value is stored. */
export type OnlyMe = readonly [
  {
    type: "https://commonfabric.org/cfc/atom/User";
    subject: CurrentPrincipal;
  },
];

export interface State extends People {
  songs: Default<Song[], [
    { number: 1; title: "Ave verum corpus, Mozart"; voices: "SATB" },
    { number: 2; title: "The Blue Bird, Stanford"; voices: "SATB" },
    { number: 3; title: "Lift Thine Eyes, Mendelssohn"; voices: "SA" },
    { number: 4; title: "Shenandoah"; voices: "TB" },
  ]>;
  rehearsals: Default<Rehearsal[], [
    { number: 1; week: 1; time: "19:30"; place: "Parish hall, Mill Street" },
    { number: 2; week: 2; time: "19:30"; place: "Parish hall, Mill Street" },
    { number: 3; week: 3; time: "18:00"; place: "St. Anne's, in the gallery" },
  ]>;
  planned: Default<Planned[], [
    { rehearsal: 1; song: 1 },
    { rehearsal: 1; song: 2 },
    { rehearsal: 2; song: 1 },
    { rehearsal: 2; song: 4 },
    { rehearsal: 3; song: 3 },
  ]>;
  singers: Default<Singer[], []>;
  answers: Default<Answer[], []>;

  /**
   * `PerUser` gives each person a list of their own, and `Confidential` makes
   * the server refuse that list to everybody else. `PerUser` alone would not
   * keep it secret. A field in `Song` could not say the same, because a list
   * with starting rows takes no such field.
   */
  notes: PerUser<Confidential<Default<Note[], []>, OnlyMe>>;

  /**
   * The note that is being written, with the same single reader. It is not
   * `PerSession`, because the browser does not always send a private value of the
   * tab to the server. `saveNote` would then be refused, and the text lost.
   */
  draft: PerUser<Confidential<Default<string, "">, OnlyMe>>;

  /**
   * The number of the song whose note this person has open, or 0. Like `draft`
   * it belongs to the person and not to the tab. Otherwise a second tab could
   * load another note into the draft, and the first one would store it here.
   */
  editing: PerUser<Default<number, 0>>;

  // What the leader has typed into the two forms.
  day: PerSession<Default<string, "">>;
  time: PerSession<Default<string, "19:30">>;
  place: PerSession<Default<string, "">>;
  title: PerSession<Default<string, "">>;
  voices: PerSession<Default<string, "SATB">>;
}

/** The day of a rehearsal. The start of 1970 was a Thursday. */
export function dayOf(
  rehearsal: { day?: number; week?: number },
  utcDay: number,
): number {
  return rehearsal.day ??
    (Math.ceil(utcDay / 7) + (rehearsal.week ?? 1) - 1) * 7;
}

/**
 * A rehearsal stays on the page for one day longer. Days are counted in UTC, and
 * on an evening in America the next one has begun there.
 */
export function isOver(day: number, utcDay: number): boolean {
  return day < utcDay - 1;
}

/** Such as "Thursday, January 7", with the year if it is not the present one. */
export function inWords(day: number, utcDay: number): string {
  const first = new Temporal.PlainDate(1970, 1, 1);
  const date = first.add({ days: day });
  const year = date.year === first.add({ days: utcDay }).year
    ? ""
    : `, ${date.year}`;
  const days = ["Mon", "Tues", "Wednes", "Thurs", "Fri", "Satur", "Sun"];
  const months = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
  ];
  return `${days[date.dayOfWeek - 1] ?? ""}day, ${
    months[date.month - 1] ?? ""
  } ${date.day}${year}`;
}

/** The singers with this voice who have said that they come. */
export function comers(
  singers: readonly Singer[],
  answers: readonly Answer[],
  rehearsal: number,
  voice: string,
): Singer[] {
  const here = answers.filter((a) => a.rehearsal === rehearsal && a.coming);
  return singers.filter((singer) =>
    singer.voice === voice && here.some((a) => a.by === singer.by)
  );
}

/** Their names, such as "Ada, Ben". */
export function namesOf(
  people: readonly Person[],
  singers: readonly Singer[],
): string {
  return people.filter((p) => singers.some((x) => x.by === p.principal))
    .map((p) => nameOf(p)).join(", ");
}

/** Whether a song of the rehearsal has this voice. */
export function isNeeded(
  songs: readonly Song[],
  planned: readonly Planned[],
  rehearsal: number,
  voice: string,
): boolean {
  const letter = voice.slice(0, 1);
  const entries = planned.filter((entry) => entry.rehearsal === rehearsal);
  return songs.some((song) =>
    song.voices.includes(letter) &&
    entries.some((entry) => entry.song === song.number)
  );
}
