/** What the page stores about chores, and the handlers that change it. */

import {
  type Default,
  handler,
  type PerSession,
  type RequiresOwner,
} from "@commonfabric/pattern-language";

import type { People, Person } from "../people.ts";
import {
  type Away,
  type Chore,
  dayOf,
  daysLeft,
  latest,
  outdated,
  type Turn,
} from "./turns.ts";

/** `People` adds the list of people and the viewer's own profile. */
export interface State extends People {
  chores: Default<Chore[], [
    { title: "Wash the dishes"; icon: "🍽️"; every: 1 },
    { title: "Feed the cat"; icon: "🐈"; every: 1 },
    { title: "Take out the trash"; icon: "🗑️"; every: 3 },
    { title: "Water the plants"; icon: "🪴"; every: 4 },
    { title: "Clean the bathroom"; icon: "🛁"; every: 7 },
  ]>;
  turns: Default<Turn[], []>;
  away: Default<Away[], []>;
  newEvery: PerSession<Default<number, 7>>;

  /** The chore that this tab has asked about, before it removes it. */
  leaving?: PerSession<Chore>;
}

/**
 * Records that the sender did a chore. `issuer` is the principal of whoever
 * sent the event. It comes from the server and not from the page, so nobody
 * can record a chore for somebody else.
 */
export const finish = handler<{ chore: Chore }, State>(
  ({ chore }, s, { issuer, time, utcDay }) => {
    if (!s.people.some((p) => p.principal === issuer)) {
      throw new Error("Join the family first.");
    }
    if (!s.chores.includes(chore)) throw new Error("That chore is gone.");
    const turns = s.turns.filter((t) => t.chore === chore);
    if (daysLeft(chore, turns, utcDay) > 0) {
      // The second of two quick presses finds the sender's own turn.
      if (latest(turns)?.by === issuer) return;
      throw new Error("Somebody has just done that.");
    }
    // Without this, the list would grow and the page would get slower each year.
    const mine = turns.filter((t) => t.by === issuer);
    for (const turn of outdated(mine, utcDay)) s.turns.remove(turn);
    s.turns.push({ chore, by: issuer, at: time });
  },
);

/**
 * Takes back the latest turn of a chore, if it was the sender's own. It must be
 * of today, or a second quick press would take back the one before it too.
 */
export const undo = handler<{ chore: Chore }, State>(
  ({ chore }, s, { issuer, utcDay }) => {
    const last = latest(s.turns.filter((t) => t.chore === chore));
    if (last === undefined || dayOf(last) !== utcDay) return;
    if (last.by !== issuer) throw new Error("Somebody else did this one.");
    s.turns.remove(last);
  },
);

/**
 * Every writer can say that somebody is away or back, because a person who has
 * left may not open this page again. Nobody has to join for this: it stores no
 * name of the sender, and a parent may look after the list and take no turns.
 */
export const setAway = handler<{ person: Person; away: boolean }, State>(
  ({ person, away }, s) => {
    const mark = s.away.find((a) => a.person === person);
    if (away && mark === undefined) s.away.push({ person });
    if (!away && mark !== undefined) s.away.remove(mark);
  },
);

/**
 * Everybody who is let into a space gets a role there. An owner may do
 * everything, a writer may change what is shared, and a reader may look. The
 * server refuses shared changes by a reader without any code here. It refuses a
 * handler with `RequiresOwner` for everybody who is not an owner.
 */
export const addChore = handler<RequiresOwner<{ title: string }>, State>(
  ({ title }, s) => {
    const trimmed = title.trim();
    if (trimmed === "") throw new Error("What is there to do?");
    s.chores.push({ title: trimmed, icon: "🧹", every: s.newEvery });
  },
);

/**
 * The page asks first. The next chore moves up when one goes, so the second of
 * two quick presses would remove that one too, with all its turns.
 */
export const askToRemove = handler<{ chore?: Chore }, State>(
  ({ chore }, s) => {
    s.leaving = chore;
  },
);

export const removeChore = handler<RequiresOwner<{ chore: Chore }>, State>(
  ({ chore }, s) => {
    for (const turn of s.turns.filter((t) => t.chore === chore)) {
      s.turns.remove(turn);
    }
    s.chores.remove(chore);
  },
);

export const chooseEvery = handler<{ days: number }, State>(({ days }, s) => {
  s.newEvery = days;
});
