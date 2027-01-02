/** What a circle of friends keeps, and what its members can do. */

import {
  type BlobRef,
  type Default,
  handler,
  type InstanceRef,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Principal,
  principalOf,
  type Wish,
} from "@commonfabric/pattern-language";

import { type Drawing, drawingFor } from "./drawings.tsx";
import { clues } from "./match.ts";
import type { NotebookPage } from "./schemas.ts";

/**
 * What a public profile space exports (`patterns/system/profile`). It has to
 * name every field, also the ones that nobody reads here.
 */
export interface ProfileView {
  profile?: { principal: Principal; displayName: string; picture?: BlobRef };
}

export interface Question {
  readonly by: Principal;
  /** The name in the asker's profile. */
  readonly name: string;
  /** Completes "Do you know anyone who". */
  readonly text: string;
  readonly why: string;
  /**
   * What a note can say about somebody who could help, with spaces between.
   * Each member's page compares it with that member's notebook, so everybody
   * in the circle can read it. The form says so to the asker.
   */
  readonly clues: string;
  readonly drawing: Drawing;
  /** Which of the five grounds the poster has. */
  readonly ground: number;
  readonly day: number;
  /** How it went. An open question has none. */
  thanks: string;
}

export interface Introduction {
  readonly question: Question;
  readonly by: Principal;
  readonly name: string;
  readonly text: string;
  readonly day: number;
}

export interface Shared {
  questions: PerSpace<Default<Question[], []>>;
  introductions: PerSpace<Default<Introduction[], []>>;
}

export interface State extends Shared {
  circle: PerSpace<Default<string, "Friends">>;
  /** The published program for a notebook. */
  notebookRoot: PerSpace<Default<string, "">>;

  /** The viewer's own notebook, in a space of their own. */
  pocket?: PerUser<InstanceRef<NotebookPage>>;
  /** The profile of the viewer, found through their home. */
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;

  /** The question the viewer has turned to. It is absent once it is taken down. */
  open?: PerSession<Question>;
  /** Whether the viewer has turned to a question. */
  turned: PerSession<Default<boolean, false>>;
  /** What the viewer is writing about that question. */
  line: PerSession<Default<string, "">>;
  text: PerSession<Default<string, "">>;
  why: PerSession<Default<string, "">>;
  hints: PerSession<Default<string, "">>;
}

type Signed = Pick<State, "profile">;

/** The name in the sender's profile. The profile has to be the sender's. */
function signature(s: Signed, issuer: Principal): string {
  const card = s.profile?.profile;
  if (
    card === undefined ||
    principalOf(card.principal, "represents-principal") !== issuer
  ) {
    throw new Error("Make a profile on your home page first.");
  }
  return card.displayName;
}

export const setLine = handler<{ value: string }, Pick<State, "line">>(
  ({ value }, s) => {
    s.line = value;
  },
);

export const setText = handler<{ value: string }, Pick<State, "text">>(
  ({ value }, s) => {
    s.text = value;
  },
);

export const setWhy = handler<{ value: string }, Pick<State, "why">>(
  ({ value }, s) => {
    s.why = value;
  },
);

export const setHints = handler<{ value: string }, Pick<State, "hints">>(
  ({ value }, s) => {
    s.hints = value;
  },
);

/** Puts a question in front of everybody. */
export const ask = handler<
  { text: string; why: string; hints: string },
  Pick<State, "questions" | "text" | "why" | "hints" | "profile">
>((e, s, { issuer, utcDay }) => {
  const name = signature(s, issuer);
  const text = e.text.trim().replace(/[\s?.…]+$/, "").slice(0, 90);
  if (text === "") throw new Error("Say what kind of person you need.");
  const wanted = clues(`${text} ${e.hints}`).slice(0, 24);
  s.questions.push({
    by: issuer,
    name,
    text,
    why: e.why.trim().slice(0, 240),
    clues: wanted.join(" "),
    drawing: drawingFor(wanted),
    ground: s.questions.length % 5,
    day: utcDay,
    thanks: "",
  });
  s.text = "";
  s.why = "";
  s.hints = "";
});

/** Turns to a question, to answer it or to say how it went. */
export const choose = handler<
  { question: Question },
  Pick<State, "open" | "turned" | "line">
>(({ question }, s) => {
  s.open = question;
  s.turned = true;
  s.line = "";
});

/** Offers somebody to the asker of a question, in the sender's words. */
export const introduce = handler<
  { question: Question; text: string },
  Pick<State, "introductions" | "line" | "profile">
>((e, s, { issuer, utcDay }) => {
  const name = signature(s, issuer);
  const text = e.text.trim().slice(0, 400);
  if (text === "") throw new Error("Say who you have in mind.");
  if (e.question.thanks !== "") throw new Error("This question is closed.");
  s.introductions.push({
    question: e.question,
    by: issuer,
    name,
    text,
    day: utcDay,
  });
  s.line = "";
});

export const takeBack = handler<
  { introduction: Introduction },
  Pick<State, "introductions">
>(({ introduction }, s, { issuer }) => {
  if (introduction.by !== issuer) {
    throw new Error("Only the person who wrote it can take it back.");
  }
  if (s.introductions.includes(introduction)) {
    s.introductions.remove(introduction);
  }
});

/** The asker says how it went, which closes the question. */
export const thank = handler<
  { question: Question; text: string },
  Pick<State, "open" | "turned" | "line">
>(({ question, text }, s, { issuer }) => {
  if (question.by !== issuer) {
    throw new Error("Only the person who asked can say how it went.");
  }
  if (question.thanks !== "") throw new Error("This question is closed.");
  const thanks = text.trim().slice(0, 240);
  if (thanks === "") throw new Error("Say how it went.");
  question.thanks = thanks;
  s.open = undefined;
  s.turned = false;
  s.line = "";
});

export const takeDown = handler<
  { question: Question },
  Pick<State, "questions" | "introductions" | "open" | "turned" | "line">
>(({ question }, s, { issuer }) => {
  if (question.by !== issuer) {
    throw new Error("Only the person who asked can take a question down.");
  }
  s.open = undefined;
  s.turned = false;
  s.line = "";
  for (
    const introduction of s.introductions.filter((i) => i.question === question)
  ) {
    s.introductions.remove(introduction);
  }
  if (s.questions.includes(question)) s.questions.remove(question);
});

/** Keeps the address of the sender's own notebook, such as one just made. */
export const keep = handler<
  {
    root: string;
    subjects: { role: string; subject: Principal }[];
    target?: InstanceRef<NotebookPage>;
  },
  Pick<State, "pocket">
>(({ target }, s) => {
  if (target !== undefined) s.pocket = target;
});
