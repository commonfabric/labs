/** What the practice room stores, and what the page computes from it. */

import type { Default } from "@commonfabric/pattern-language";

import type { Person } from "../people.ts";

/** Something to learn. */
export interface Piece {
  title: string;

  /** Beats in a bar, for the metronome. */
  beats: number;

  /** The tempo at which everybody begins. */
  start: number;

  /** The tempo at which the piece is meant to be played. */
  goal: number;
}

/** One entry of the log. */
export interface Practice {
  piece: Piece;
  by: Person;
  minutes: number;
  tempo: number;
  note: Default<string, "">;

  /** Days since 1970. */
  day: number;
}

export const SLOWEST = 30;
export const FASTEST = 240;

/** The traditional word for a tempo. */
export function tempoName(tempo: number): string {
  if (tempo < 60) return "Largo";
  if (tempo < 76) return "Adagio";
  if (tempo < 108) return "Andante";
  if (tempo < 120) return "Moderato";
  if (tempo < 168) return "Allegro";
  return "Presto";
}

/** The fastest tempo that a person has logged for a piece. */
export function reached(
  log: readonly Practice[],
  piece: Piece,
  person: Person | undefined,
): number {
  let best = piece.start;
  for (const entry of log) {
    if (entry.piece === piece && entry.by === person && entry.tempo > best) {
      best = entry.tempo;
    }
  }
  return best;
}

/** How many of the numbers before this place in the list are equal to it. */
export function ahead(tempos: readonly number[], place: number): number {
  return tempos.slice(0, place).filter((one) => one === tempos[place]).length;
}

/** How far a tempo is on the way from the start to the goal, in percent. */
export function progress(piece: Piece, tempo: number): number {
  const way = piece.goal - piece.start;
  if (way <= 0) return 100;
  return Math.max(0, Math.min(100, 100 * (tempo - piece.start) / way));
}

/** The minutes that a person practiced on one day, or on all days of the log. */
export function minutesOf(
  log: readonly Practice[],
  person: Person,
  day?: number,
): number {
  let sum = 0;
  for (const entry of log) {
    if (entry.by === person && (day === undefined || entry.day === day)) {
      sum += entry.minutes;
    }
  }
  return sum;
}

/** A length of time in words, such as "2 min 5 s". */
export function duration(seconds: number): string {
  const minutes = Math.floor(seconds / 60);
  const rest = seconds % 60;
  if (minutes === 0) return `${rest} s`;
  return rest === 0 ? `${minutes} min` : `${minutes} min ${rest} s`;
}

/** A day of the log, as seen from `today`. */
export function dayName(day: number, today: number): string {
  if (day === today) return "Today";
  if (day === today - 1) return "Yesterday";
  const date = new Temporal.PlainDate(1970, 1, 1).add({ days: day });
  const months = "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec".split(" ");
  const name = `${months[date.month - 1] ?? ""} ${date.day}`;
  const thisYear = new Temporal.PlainDate(1970, 1, 1).add({ days: today }).year;
  return date.year === thisYear ? name : `${name}, ${date.year}`;
}
