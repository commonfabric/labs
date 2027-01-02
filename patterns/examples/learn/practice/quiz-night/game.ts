/** What the quiz stores, who may read an answer, and every move of the game. */

import {
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  type PerSession,
  type PerUser,
  type Principal,
  type RequiresOwner,
  type UserRole,
} from "@commonfabric/pattern-language";

import type { People, Person } from "../../people.ts";
import { numberIn } from "./numbers.ts";
import type { Question, Questions } from "./questions.ts";

/** Only the person who is acting when the value is stored. */
type OnlyMe = readonly [
  {
    type: "https://commonfabric.org/cfc/atom/User";
    subject: CurrentPrincipal;
  },
];

/** What a player said. */
export interface Answer {
  question: Question;
  by: Principal;
  number: number;

  /** Set if this is the right number, from the player who asked. */
  right?: boolean;
}

export interface State extends People {
  questions: Questions;

  /** The question on the table. At first, the first one. */
  current?: Question;

  /** Who has answered the question on the table. Each question begins anew. */
  given: Default<Principal[], []>;

  /**
   * Who can read `answers`. The list is empty while people answer, so the
   * server gives the answers to nobody, not even to those who wrote them. The
   * last answer puts all players here. Whoever creates the page passes `[]`.
   */
  readers: Principal[];

  answers: Confidential<Default<Answer[], []>, readonly [UserRole<"readers">]>;

  /** How many answers there are. Everybody can know that. */
  stored: Default<number, 0>;

  /** A player's own latest number, to show it while `answers` is closed. */
  mine: PerUser<Confidential<Default<number, 0>, OnlyMe>>;

  /** What this tab has typed, and the question that it is for. */
  draft: PerSession<Default<string, "">>;
  draftFor: PerSession<Question | undefined>;
  newQuestion: PerSession<Default<string, "">>;
  newNumber: PerSession<Default<string, "">>;
}

/**
 * After so many answers there is no next question. An array holds at most 4,096
 * elements, and a page with more answers opens for nobody who may read them. For
 * six players, this is more than a year of weekly evenings.
 */
export const FULL = 3500;

/**
 * What a tab has typed for `question`. The others can go on while somebody is
 * still typing, and then the number belongs to an older question.
 */
export function draftOf(
  draft: string,
  draftFor: Question | undefined,
  question: Question | undefined,
): string {
  return draftFor === question ? draft : "";
}

/**
 * Stores an answer where nobody can read it yet. A player answers once, because
 * this handler cannot read `answers` either and could not replace the old one.
 *
 * The page sends no text, and the handler takes the stored draft. The number that
 * the page shows can lack its last digit if somebody presses right after typing.
 */
export const answer = handler<{ question: Question; text?: string }, State>(
  ({ question, text }, s, { issuer }) => {
    if (s.readers.length > 0 || question !== (s.current ?? s.questions.at(0))) {
      throw new Error("The answers to this question are open.");
    }
    if (!s.people.some((p) => p.principal === issuer)) {
      throw new Error("Join the quiz first.");
    }
    if (s.people.length < 2) throw new Error("Wait for a second player.");
    if (s.given.includes(issuer)) {
      throw new Error("You have answered this one.");
    }
    const number = numberIn(text ?? draftOf(s.draft, s.draftFor, question));
    if (number === undefined) throw new Error("Answer with a number.");
    s.answers.push({ question, by: issuer, number });
    s.stored += 1;
    s.mine = number;
    s.draft = "";
    s.given = [...s.given, issuer];
    if (s.people.every((p) => s.given.includes(p.principal))) {
      question.opened = true;
      s.readers = s.people.map((p) => p.principal);
    }
  },
);

/** Closes the old answers again, together with the change of the question. */
export const next = handler<{ after: Question }, State>(
  ({ after }, s, { issuer }) => {
    if (!s.people.some((p) => p.principal === issuer)) {
      throw new Error("Join the quiz first.");
    }
    // Two people can press at the same time. The later press must not close the
    // answers to a question that has been opened since.
    if (after !== (s.current ?? s.questions.at(0))) return;
    if (after.opened !== true) throw new Error("Somebody is still thinking.");
    if (s.stored >= FULL) throw new Error("This quiz is full.");
    const following = s.questions.find((q) => q.opened !== true);
    if (following === undefined) throw new Error("Ask a question of your own.");
    s.readers = [];
    s.given = [];
    s.current = following;
  },
);

/** A player asks. Their number is the right one, and as closed as the others. */
export const ask = handler<{ question?: string; text?: string }, State>(
  (e, s, { issuer }) => {
    if (!s.people.some((p) => p.principal === issuer)) {
      throw new Error("Join the quiz first.");
    }
    const now = s.current ?? s.questions.at(0);
    if (now?.opened !== true) throw new Error("Somebody is still thinking.");
    if (s.stored >= FULL) throw new Error("This quiz is full.");
    const asked = (e.question ?? s.newQuestion).trim();
    if (asked === "") throw new Error("What is the question?");
    const number = numberIn(e.text ?? s.newNumber);
    if (number === undefined) throw new Error("The answer has to be a number.");
    s.readers = [];
    s.questions.push({ text: asked, unit: "" });
    const question = s.questions.at(-1);
    if (question === undefined) return;
    s.current = question;
    s.answers.push({ question, by: issuer, number, right: true });
    s.stored += 1;
    s.mine = number;
    s.given = [issuer];
    s.newQuestion = "";
    s.newNumber = "";
  },
);

/**
 * Goes on without somebody who does not answer. They can join again and keep
 * their points. This can be the act that opens the answers.
 */
export const goOnWithout = handler<RequiresOwner<{ person: Person }>, State>(
  ({ person }, s) => {
    const question = s.current ?? s.questions.at(0);
    if (question === undefined || question.opened === true) return;
    if (s.given.includes(person.principal)) return;
    const rest = s.people.filter((p) => p.principal !== person.principal);
    // Without other players there are no answers to open.
    if (
      rest.length > 0 && rest.every((p) => s.given.includes(p.principal))
    ) {
      question.opened = true;
      s.readers = rest.map((p) => p.principal);
    }
    s.people.remove(person);
  },
);

type Typed = { detail: { value: string } };

export const write = handler<{ question: Question; value: string }, State>(
  ({ question, value }, s) => {
    s.draft = value;
    s.draftFor = question;
  },
);

export const writeQuestion = handler<Typed, State>((e, s) => {
  s.newQuestion = e.detail.value;
});

export const writeNumber = handler<Typed, State>((e, s) => {
  s.newNumber = e.detail.value;
});
