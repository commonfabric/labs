/** Everything that changes the page. An owner of the space is the host. */

import {
  handler,
  type PatternState,
  type RequiresOwner,
} from "@commonfabric/pattern-language";

import { isOver } from "./dates.ts";
import type { Can, State } from "./dinner.ts";

/** Removes what is over, so that the page stays small over the years. */
function forgetOld(s: PatternState<State>, utcDay: number) {
  for (const old of s.evenings.filter((e) => isOver(e.day, utcDay))) {
    s.evenings.remove(old);
  }
  for (const old of s.answers.filter((a) => isOver(a.day, utcDay))) {
    s.answers.remove(old);
  }
}

/**
 * Stores what the sender says about a day. The event names no person, so nobody
 * can answer for somebody else. A yes to a day that is not on the list proposes
 * it. If two people propose the same day at once, the server runs one event
 * after the other, and the second one finds the evening of the first.
 */
export const answer = handler<{ day: number; can: Can }, State>(
  ({ day, can }, s, { issuer, utcDay }) => {
    // Friends still say whether they come on the day that the host has settled.
    if (s.settled !== undefined && day !== s.settled) {
      throw new Error("The date is settled.");
    }
    if (!s.people.some((p) => p.principal === issuer)) {
      throw new Error("Say who you are first.");
    }
    if (!Number.isInteger(day) || isOver(day, utcDay) || day > utcDay + 365) {
      throw new Error("Choose a day from today on, within a year.");
    }
    forgetOld(s, utcDay);

    const evening = s.evenings.find((e) => e.day === day);
    if (evening === undefined || evening.off === true) {
      if (can !== "yes") throw new Error("This evening is off the list.");
      if (s.evenings.filter((e) => e.off !== true).length >= 20) {
        throw new Error("There are 20 evenings already. Take one off first.");
      }
      if (evening === undefined) {
        s.evenings.push({ day, by: issuer });
      } else {
        evening.off = false;
        evening.by = issuer;
      }
    }

    const mine = s.answers.find((a) => a.day === day && a.by === issuer);
    if (mine === undefined) s.answers.push({ day, by: issuer, can });
    else mine.can = can;
  },
);

/**
 * Takes back a proposal of the sender, and their answer with it, as long as
 * nobody else has answered.
 */
export const takeBack = handler<{ day: number }, State>(
  ({ day }, s, { issuer }) => {
    if (s.settled !== undefined) throw new Error("The date is settled.");
    const evening = s.evenings.find((e) => e.day === day);
    if (evening === undefined) return;
    if (evening.by !== issuer) throw new Error("Somebody else proposed this.");
    if (s.answers.some((a) => a.day === day && a.by !== issuer)) {
      throw new Error("Others have answered. Ask the host to take it off.");
    }
    evening.off = true;
    for (const mine of s.answers.filter((a) => a.day === day)) {
      s.answers.remove(mine);
    }
  },
);

/** The host can take off any evening. */
export const takeOff = handler<RequiresOwner<{ day: number }>, State>(
  ({ day }, s) => {
    if (s.settled !== undefined) throw new Error("The date is settled.");
    const evening = s.evenings.find((e) => e.day === day);
    if (evening !== undefined) evening.off = true;
  },
);

/** Ends the search. From here on the page is the invitation. */
export const settle = handler<RequiresOwner<{ day: number }>, State>(
  ({ day }, s, { utcDay }) => {
    // The second of two quick presses must not change the date.
    if (s.settled !== undefined) return;
    if (isOver(day, utcDay)) throw new Error("This evening is over.");
    const evening = s.evenings.find((e) => e.day === day);
    if (evening === undefined || evening.off === true) {
      throw new Error("This evening is off the list.");
    }
    if (!s.answers.some((a) => a.day === day && a.can !== "no")) {
      throw new Error("Nobody can come on this evening.");
    }
    s.settled = day;
  },
);

/** Goes back to the answers, or begins the search for the next dinner. */
export const reopen = handler<RequiresOwner<void>, State>(
  (_, s, { utcDay }) => {
    s.settled = undefined;
    forgetOld(s, utcDay);
  },
);

/**
 * Takes the sender and their answers off the page, and the evenings that nobody
 * else has answered for. A settled evening stays.
 */
export const leave = handler<void, State>((_, s, { issuer }) => {
  const mine = s.answers.filter((a) => a.by === issuer);
  for (const evening of s.evenings) {
    const day = evening.day;
    if (day === s.settled) continue;
    const others = s.answers.some((a) => a.day === day && a.by !== issuer);
    if (!others && mine.some((a) => a.day === day)) evening.off = true;
  }
  for (const old of mine) s.answers.remove(old);
  for (const me of s.people.filter((p) => p.principal === issuer)) {
    s.people.remove(me);
  }
});

export const setTitle = handler<RequiresOwner<{ text: string }>, State>(
  ({ text }, s) => {
    const title = text.trim().slice(0, 80);
    if (title === "") throw new Error("What is the evening called?");
    s.title = title;
  },
);

export const setWhere = handler<RequiresOwner<{ text: string }>, State>(
  ({ text }, s) => {
    s.where = text.trim().slice(0, 200);
  },
);

/**
 * Turns the calendar of this tab. Two quick presses send the same `shown`, so
 * the stored month counts first.
 */
export const turn = handler<{ shown: number; by: number }, State>(
  ({ shown, by }, s) => {
    s.month = (s.month ?? shown) + by;
  },
);
