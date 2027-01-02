/** What the page stores, when a rule counts, and every way to change it. */

import {
  type Default,
  handler,
  type PerSession,
  type RequiresOwner,
  type TrustedActionWrite,
} from "@commonfabric/pattern-language";

import { nameOf, type People, type Person } from "../../people.ts";

/** A rule that somebody has put forward. Whether it counts is never stored. */
export interface Rule {
  text: string;

  /**
   * Who wrote the words as they are now, under the name given on joining. The
   * name in a profile can be private, and the server does not store a private
   * name where others can read it. Absent for the first rules.
   */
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
   * record of a press on a button that showed them. So nobody can write a yes for
   * somebody else, and a program cannot write one for the person it works for.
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

  /** The rule that this tab changes, and its words when the person began. */
  changing: PerSession<Rule | undefined>;
  wordsThen: PerSession<Default<string, "">>;
}

/**
 * The people who say yes to a rule as it is now. A yes belongs to a person who
 * lives here and to the words that they read. So it stops counting when the
 * words change, and counts again if they come back.
 */
export function inFavor(
  people: readonly Person[],
  yeses: readonly Yes[],
  rule: Rule,
): Person[] {
  // First the few yeses to this rule, then the people: with many rules, going
  // through every yes for each person is more work than a page may do.
  const own = yeses.filter((yes) =>
    yes.rule === rule && !yes.takenBack && yes.words === rule.text
  );
  return people.filter((person) => own.some((yes) => yes.person === person));
}

/** A rule counts while everybody who lives here says yes to its words. */
export function counts(
  people: readonly Person[],
  yeses: readonly Yes[],
  rule: Rule,
): boolean {
  return people.length > 0 && rule.aside !== true &&
    inFavor(people, yeses, rule).length === people.length;
}

/** The names of those who are not in `yes`, such as "Ada, Ben". */
export function missing(
  people: readonly Person[],
  yes: readonly Person[],
): string {
  return people.filter((person) => !yes.includes(person))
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

/**
 * A page that needs too much work to compute does not open for anybody, and then
 * nobody can repair it. With 30 rules on which everybody agreed, the page still
 * opened in a test with four people and the longest texts, and with ten people
 * and short texts. Many more people can still be too much.
 */
const MOST_RULES = 30;
const MOST_CHARACTERS = 300;

function isFull(rules: readonly Rule[]): boolean {
  return rules.filter((rule) => rule.aside !== true).length >= MOST_RULES;
}

export const propose = handler<{ message: string }, State>(
  ({ message }, s, { issuer }) => {
    const me = s.people.find((person) => person.principal === issuer);
    const text = message.trim();
    if (me === undefined) throw new Error("Move in first.");
    if (text === "") throw new Error("Write the rule first.");
    if (text.length > MOST_CHARACTERS) throw new Error("Make it shorter.");
    if (isFull(s.rules)) throw new Error("Set one of the others aside first.");
    s.rules.push({ text, wordedBy: me.name });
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

/** Opens the field for new words. Without a rule, it closes the field. */
export const startChange = handler<{ rule?: Rule }, State>(({ rule }, s) => {
  s.changing = rule;
  s.wordsThen = rule?.text ?? "";
});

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
    if (text.length > MOST_CHARACTERS) throw new Error("Make it shorter.");
    if (rule.text !== was) {
      throw new Error("Somebody else has changed the words. Read them again.");
    }
    s.changing = undefined;
    if (text === was) return;
    rule.text = text;
    rule.wordedBy = me.name;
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
    if (!aside && rule.aside === true && isFull(s.rules)) {
      throw new Error("Set one of the others aside first.");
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
