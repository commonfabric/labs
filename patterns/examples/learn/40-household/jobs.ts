/** Whose turn each chore is and when it is due, on the clock of the home. */

import { handler, type Principal } from "@commonfabric/pattern-language";

import type { State as ChoreState } from "../21-family-chores/chores.ts";
import {
  atHome,
  type Away,
  type Chore,
  latest,
  outdated,
  type Turn,
  whoseTurn,
} from "../21-family-chores/turns.ts";
import type { Person } from "../people.ts";
import { dayIn, type State as CalendarState } from "./calendar.ts";

export interface State extends ChoreState, CalendarState {}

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

/** `allTurns` may hold the turns of other chores too. */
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
  return {
    left: daysLeft(chore, last, zone, today),
    next: whoseTurn(atHome(people, away), turns, chores.indexOf(chore))
      ?.principal,
    doneBy: last !== undefined && dayIn(zone, last.at) === today
      ? last.by
      : undefined,
  };
}

/** Does what `finish` of 21 does, with the days of the home. */
export const finish = handler<{ chore: Chore }, State>(
  ({ chore }, s, { issuer, time }) => {
    if (!s.people.some((p) => p.principal === issuer)) {
      throw new Error("Join the family first.");
    }
    if (!s.chores.includes(chore)) throw new Error("That chore is gone.");
    const turns = s.turns.filter((t) => t.chore === chore);
    const last = latest(turns);
    const today = dayIn(s.zone, time);
    if (daysLeft(chore, last, s.zone, today) > 0) {
      // The second of two quick presses finds the sender's own turn.
      if (last?.by === issuer) return;
      throw new Error("Somebody has just done that.");
    }
    // `outdated` counts UTC days. That may keep a turn for a day more or less,
    // and nobody sees it, because this page does not count the turns of a week.
    const mine = turns.filter((t) => t.by === issuer);
    for (const turn of outdated(mine, today)) s.turns.remove(turn);
    s.turns.push({ chore, by: issuer, at: time });
  },
);

/** Does what `undo` of 21 does, until the day of the home ends. */
export const undo = handler<{ chore: Chore }, State>(
  ({ chore }, s, { issuer, time }) => {
    const last = latest(s.turns.filter((t) => t.chore === chore));
    if (last === undefined) return;
    if (dayIn(s.zone, last.at) !== dayIn(s.zone, time)) return;
    if (last.by !== issuer) throw new Error("Somebody else did this one.");
    s.turns.remove(last);
  },
);
