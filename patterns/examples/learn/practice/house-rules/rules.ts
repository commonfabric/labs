/** What the page stores, when a rule counts, and every way to change it. */

import {
  type Default,
  handler,
  type RequiresOwner,
  type TrustedActionWrite,
} from "@commonfabric/pattern-language";

import { nameOf, type People, type Person } from "../../people.ts";

/** A rule that somebody has put forward. Whether it counts is never stored. */
export interface Rule {
  text: string;

  /** Who wrote the words as they are now. Absent for the first rules. */
  wordedBy?: string;

  /** True while nobody wants to talk about it. */
  aside?: boolean;
}

/** The yes of one person to one rule. */
export interface Yes {
  /** Optional, because a person can move out. */
  person?: Person;
  rule: Rule;

  /**
   * The words that the person read. Only `sayYes` writes them, and only with the
   * record of a press on a button that showed them. So nobody can say yes for
   * somebody else, and no program can do it for the person it works for.
   */
  words: TrustedActionWrite<string, typeof sayYes, "SayYes", "HouseRules">;

  /** Taking a yes back needs no proof, so this is an ordinary field. */
  takenBack: boolean;
}

export interface State extends People {
  rules: Default<Rule[], [
    { text: "Whoever empties the coffee jar buys the next one." },
    { text: "Shoes stay in the hall." },
    { text: "Quiet after eleven, except on Saturdays." },
  ]>;

  yeses: Default<Yes[], []>;
}

/**
 * A yes belongs to a person who lives here and to the words that they read. So
 * it stops counting when the words change, and counts again if they come back.
 */
export function saysYes(
  yeses: readonly Yes[],
  rule: Rule,
  person: Person,
): boolean {
  return yeses.some((yes) =>
    yes.rule === rule && yes.person === person && !yes.takenBack &&
    yes.words === rule.text
  );
}

/** A rule counts while everybody who lives here says yes to its words. */
export function counts(
  people: readonly Person[],
  yeses: readonly Yes[],
  rule: Rule,
): boolean {
  return people.length > 0 && rule.aside !== true &&
    people.every((person) => saysYes(yeses, rule, person));
}

/** The names of those whose yes is missing, such as "Ada, Ben". */
export function missing(
  people: readonly Person[],
  yeses: readonly Yes[],
  rule: Rule,
): string {
  return people.filter((person) => !saysYes(yeses, rule, person))
    .map((person) => nameOf(person)).join(", ");
}

/** The words that a person said yes to, if the rule has other words now. */
export function earlierWords(
  yeses: readonly Yes[],
  rule: Rule,
  person: Person,
): string {
  return yeses.find((yes) =>
    yes.rule === rule && yes.person === person && !yes.takenBack &&
    yes.words !== rule.text
  )?.words ?? "";
}

export const propose = handler<{ message: string }, State>(
  ({ message }, s, { issuer }) => {
    const me = s.people.find((person) => person.principal === issuer);
    const text = message.trim();
    if (me === undefined) throw new Error("Move in first.");
    if (text === "") throw new Error("Write the rule first.");
    s.rules.push({ text, wordedBy: nameOf(me) });
  },
);

export const sayYes = handler<{ rule: Rule }, State>(
  ({ rule }, s, { issuer }) => {
    const me = s.people.find((person) => person.principal === issuer);
    if (me === undefined) throw new Error("Move in first.");
    const mine = s.yeses.find((yes) => yes.rule === rule && yes.person === me);
    if (mine === undefined) {
      s.yeses.push({ person: me, rule, words: rule.text, takenBack: false });
    } else {
      mine.words = rule.text;
      mine.takenBack = false;
    }
  },
);

export const takeBack = handler<{ rule: Rule }, State>(
  ({ rule }, s, { issuer }) => {
    for (const yes of s.yeses) {
      if (yes.rule === rule && yes.person?.principal === issuer) {
        yes.takenBack = true;
      }
    }
  },
);

/**
 * Everybody who lives here may change the words, because that takes nothing
 * from anybody: each yes was for the old words. `was` keeps two people from
 * writing over each other.
 */
export const reword = handler<
  { rule: Rule; was: string; message: string },
  State
>(
  ({ rule, was, message }, s, { issuer }) => {
    const me = s.people.find((person) => person.principal === issuer);
    const text = message.trim();
    if (me === undefined) throw new Error("Move in first.");
    if (text === "") throw new Error("Write the new words first.");
    if (rule.text !== was) {
      throw new Error("Somebody else has changed the words. Read them again.");
    }
    if (text === was) return;
    rule.text = text;
    rule.wordedBy = nameOf(me);
  },
);

/** A rule is never deleted. One that counts has to lose a yes first. */
export const setAside = handler<{ rule: Rule; aside: boolean }, State>(
  ({ rule, aside }, s, { issuer }) => {
    if (!s.people.some((person) => person.principal === issuer)) {
      throw new Error("Move in first.");
    }
    if (aside && counts(s.people, s.yeses, rule)) {
      throw new Error("This rule counts. Somebody has to take a yes back.");
    }
    rule.aside = aside;
  },
);

/** Somebody who comes back gets a new row, and is asked everything again. */
export const moveOut = handler<void, State>((_, s, { issuer }) => {
  const me = s.people.find((person) => person.principal === issuer);
  if (me !== undefined) s.people.remove(me);
});

/** For somebody who has left without a word. */
export const hasMovedOut = handler<RequiresOwner<{ person: Person }>, State>(
  ({ person }, s) => {
    s.people.remove(person);
  },
);
