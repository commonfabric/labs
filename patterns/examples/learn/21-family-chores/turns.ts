/** Works out whose turn a chore is and when it is due, and says it in words. */

import type { Principal } from "@commonfabric/pattern-language";

import type { Person } from "../people.ts";

export interface Chore {
  title: string;
  icon: string;

  /** Days from one time to the next. */
  every: number;
}

/** Somebody did a chore. */
export interface Turn {
  chore: Chore;

  /** The principal of that person, which stays the same under a new name. */
  by: Principal;

  /** Seconds since 1970. */
  at: number;
}

/** Somebody who takes no turns now, on a trip or after moving out. */
export interface Away {
  person: Person;
}

/**
 * The day of a turn, counted as `utcDay` counts days. These days begin at
 * midnight in Greenwich, which is in the afternoon in California.
 */
export function dayOf(turn: Turn): number {
  return Math.floor(turn.at / 86400);
}

export function latest(turns: Turn[]): Turn | undefined {
  let last: Turn | undefined = undefined;
  for (const turn of turns) {
    if (last === undefined || turn.at > last.at) last = turn;
  }
  return last;
}

/**
 * The person who has not done this chore for the longest time. Before the
 * first turns, the order of the list decides. `first` is the position at which
 * it begins, so that each chore can begin with another person.
 */
export function whoseTurn(
  people: Person[],
  turns: Turn[],
  first: number,
): Person | undefined {
  if (people.length === 0) return undefined;
  const start = first % people.length;
  let next: Person | undefined = undefined;
  let longestAgo = 0;
  for (const person of [...people.slice(start), ...people.slice(0, start)]) {
    const last = latest(turns.filter((t) => t.by === person.principal));
    const at = last === undefined ? 0 : last.at;
    if (next === undefined || at < longestAgo) {
      next = person;
      longestAgo = at;
    }
  }
  return next;
}

/**
 * The people who take turns. The others are left out before `whoseTurn()`, or
 * each chore would wait for them, as they did it longest ago.
 */
export function atHome(people: Person[], away: Away[]): Person[] {
  return people.filter((p) => !away.some((a) => a.person === p));
}

/**
 * The turns of one person at one chore that decide nothing any more. The latest
 * one decides whose turn it is, and the page counts the turns of a week.
 */
export function outdated(turns: Turn[], today: number): Turn[] {
  const last = latest(turns);
  return turns.filter((t) => t !== last && dayOf(t) <= today - 7);
}

/** Days until a chore is due again, from all its turns. */
export function daysLeft(chore: Chore, turns: Turn[], today: number): number {
  const last = latest(turns);
  return last === undefined
    ? 0
    : Math.max(0, dayOf(last) + chore.every - today);
}

export function rhythm(every: number): string {
  return every === 1 ? "every day" : `every ${every} days`;
}

export function turnText(name: string, mine: boolean): string {
  if (mine) return "Your turn";
  return name === "" ? "Waits for somebody" : `${name}’s turn`;
}

export function inDays(days: number): string {
  return days === 1 ? "tomorrow" : `in ${days} days`;
}
