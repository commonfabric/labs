/** Whose turn each chore is and when it is due, on the clock of the home. */

import {
  type Default,
  handler,
  type Principal,
} from "@commonfabric/pattern-language";

import type { State as ChoreState } from "../21-family-chores/chores.ts";
import {
  type Chore,
  latest,
  type Turn,
  whoseTurn,
} from "../21-family-chores/turns.ts";
import type { Person } from "../people.ts";
import { dayIn, type State as CalendarState } from "./calendar.ts";

/** Somebody takes no turns for now. */
export interface Away {
  person: Person;
}

export interface State extends ChoreState, CalendarState {
  away: Default<Away[], []>;
}

/** What the page needs to know about a chore today. */
export interface Job {
  /** Days until it is due, 0 for today. */
  left: number;

  /** Whose turn it is next, if anybody has joined. */
  next: Principal | undefined;

  /** Who did it today. */
  doneBy: Principal | undefined;
}

/**
 * 21 has `daysLeft()` for this, but it counts UTC days. In Sydney a UTC day
 * ends late in the morning, so at breakfast the page would say that the
 * cat was fed, although that was yesterday.
 */
function daysLeft(
  chore: Chore,
  last: Turn | undefined,
  zone: string,
  today: number,
): number {
  return last === undefined
    ? 0
    : Math.max(0, dayIn(zone, last.at) + chore.every - today);
}

/**
 * `allTurns` may hold the turns of other chores too. Somebody who is away gets no
 * turn. Without that, each chore would wait for them until they are back, since
 * it is always the turn of the person who did it longest ago.
 */
export function jobOf(
  chore: Chore,
  chores: Chore[],
  allTurns: Turn[],
  people: Person[],
  away: Away[],
  zone: string,
  today: number,
): Job {
  const turns = allTurns.filter((t) => t.chore === chore);
  const last = latest(turns);
  const here = people.filter((p) => !away.some((a) => a.person === p));
  return {
    left: daysLeft(chore, last, zone, today),
    next: whoseTurn(here, turns, chores.indexOf(chore))?.principal,
    doneBy: last !== undefined && dayIn(zone, last.at) === today
      ? last.by
      : undefined,
  };
}

/**
 * Does what `finish` of 21 does, with the days of the home. It also deletes turns
 * that no longer matter, so that the page is as fast after a year as at first.
 */
export const finish = handler<{ chore: Chore }, State>(
  ({ chore }, s, { issuer, time }) => {
    if (!s.people.some((p) => p.principal === issuer)) {
      throw new Error("Join the family first.");
    }
    if (!s.chores.includes(chore)) throw new Error("That chore is gone.");
    const turns = s.turns.filter((t) => t.chore === chore);
    const last = latest(turns);
    if (daysLeft(chore, last, s.zone, dayIn(s.zone, time)) > 0) {
      throw new Error("Somebody has just done that.");
    }
    // Keep the last one from before, which counts again after an undo.
    const mine = turns.filter((t) => t.by === issuer);
    const before = latest(mine);
    for (const turn of mine) {
      if (turn !== before) s.turns.remove(turn);
    }
    s.turns.push({ chore, by: issuer, at: time });
  },
);

/** Anybody can say who is away, because the traveler may forget it. */
export const setAway = handler<{ person: Person; away: boolean }, State>(
  ({ person, away }, s) => {
    const mark = s.away.find((a) => a.person === person);
    if (away && mark === undefined) s.away.push({ person });
    if (!away && mark !== undefined) s.away.remove(mark);
  },
);
