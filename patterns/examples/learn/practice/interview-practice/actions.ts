/** What is stored, and everything that changes it. */

import {
  type Default,
  handler,
  type PatternState,
  type PerSession,
  type PerUser,
} from "@commonfabric/pattern-language";
import { type Kind, starterAfter } from "./questions.ts";
import {
  LONGEST_ABOUT,
  LONGEST_ANSWER,
  LONGEST_QUESTION,
  LOOK_BACK,
  openQuestion,
  readReply,
  type Round,
  type Talk,
  textFor,
} from "./rounds.ts";

export interface State {
  talks: Default<Talk[], []>;
  rounds: Default<Round[], []>;

  /** The practice that the page shows. */
  open?: Talk;

  /** The round that the model is reading. It reads one at a time. */
  asked?: Round;

  /** Counts the requests. Each one has a number that was not used before. */
  attempt: Default<number, 0>;

  // What this tab has entered for a new practice, and whether it shows the form.
  kind: PerSession<Default<Kind, "job">>;
  about: PerSession<Default<string, "">>;
  starting: PerSession<Default<boolean, false>>;

  /** The answer that a person is writing. It is still there after a reload. */
  draft: PerUser<Default<string, "">>;

  /** How many rounds this tab shows. */
  shown: PerSession<Default<number, 2>>;
}

export const chooseKind = handler<{ kind: Kind }, State>(({ kind }, s) => {
  s.kind = kind;
});

export const writeAbout = handler<{ value: string }, State>(({ value }, s) => {
  s.about = value.slice(0, LONGEST_ABOUT);
});

export const writeDraft = handler<{ value: string }, State>(({ value }, s) => {
  s.draft = value;
});

/**
 * The button sends nothing, and the handler takes what is stored. What the page
 * shows can lack the last letter if somebody presses right after typing it.
 */
export const start = handler<{ kind?: Kind; about?: string }, State>((e, s) => {
  const kind = e.kind ?? s.kind;
  const about = (e.about ?? s.about).trim().slice(0, LONGEST_ABOUT);
  // The second of two quick presses opens the same practice.
  const last = s.talks.at(-1);
  const isNew = last === undefined || last.kind !== kind ||
    last.about !== about || s.rounds.some((round) => round.talk === last);
  if (isNew) s.talks.push({ kind, about, question: "" });
  s.open = s.talks.at(-1);
});

/** Empties the form after `start`. It changes only the tab, so it runs at once. */
export const clearStart = handler<void, State>((_, s) => {
  s.about = "";
  s.starting = false;
});

export const setStarting = handler<{ starting: boolean }, State>((e, s) => {
  s.starting = e.starting;
});

export const openTalk = handler<{ talk: Talk }, State>(({ talk }, s) => {
  s.open = talk;
});

export const setAbout = handler<{ talk: Talk; value: string }, State>(
  ({ talk, value }) => {
    talk.about = value.trim().slice(0, LONGEST_ABOUT);
  },
);

/** Only a practice without rounds can go, so that no round is lost with it. */
export const removeTalk = handler<{ talk: Talk }, State>(({ talk }, s) => {
  if (s.rounds.some((round) => round.talk === talk)) {
    throw new Error("Throw its rounds away first.");
  }
  if (s.open === talk) s.open = s.talks.filter((one) => one !== talk).at(-1);
  s.talks.remove(talk);
});

/** The rounds of one practice. */
function roundsOf(s: PatternState<State>, talk: Talk): Round[] {
  return s.rounds.filter((round) => round.talk === talk);
}

/** The question on the card of a practice. */
function questionNow(s: PatternState<State>, talk: Talk): string {
  return openQuestion(talk, roundsOf(s, talk), s.asked);
}

/** Sends one answer to the model. A request that it was working on is given up. */
function askModel(s: PatternState<State>, round: Round): void {
  const before = s.asked;
  if (before !== undefined && before !== round) before.problem = "Left";
  const earlier = new Set<string>(
    roundsOf(s, round.talk).map((one) => one.question),
  );
  earlier.delete(round.question);
  const latest = [...earlier].slice(-LOOK_BACK);
  round.sent = textFor(round.talk, latest, round.question, round.answer);
  round.problem = "";
  s.asked = round;
  s.attempt += 1;
}

/**
 * Keeps an answer. This never waits for the model. The button sends no text, and
 * the handler takes the draft.
 */
export const answer = handler<
  { question: string; text?: string; ask: boolean },
  State
>((e, s, { time }) => {
  const talk = s.open;
  if (talk === undefined) return;
  const rounds = roundsOf(s, talk);
  const last = rounds.at(-1);
  const text = (e.text ?? s.draft).trim();
  if (text === "") {
    // The second of two quick presses finds the field empty.
    if (last !== undefined && time - last.time < 3) return;
    throw new Error("Write your answer first.");
  }
  if (text.length > LONGEST_ANSWER) {
    throw new Error("This is too long to say in one answer. Shorten it.");
  }
  if (e.question !== questionNow(s, talk)) {
    throw new Error("The question has changed. Read it again.");
  }
  // A refusal keeps the text in the field, because nothing of it is stored.
  if (e.text === undefined) s.draft = "";
  talk.question = "";
  s.rounds.push({
    talk,
    question: e.question,
    answer: text,
    nth: 1 + rounds.filter((round) => round.question === e.question).length,
    time,
    sent: "",
    feedback: "",
    next: "",
    problem: "",
  });
  const round = s.rounds.at(-1);
  if (e.ask && round !== undefined) askModel(s, round);
});

/** `attempt` is the last request that the page knew. A second press is late. */
export const ask = handler<{ round: Round; attempt: number }, State>(
  ({ round, attempt }, s) => {
    if (attempt !== s.attempt) return;
    // The card keeps its question, which somebody may be answering.
    round.talk.question = questionNow(s, round.talk);
    askModel(s, round);
  },
);

/**
 * No button sends this event. `once` does, when the model has replied. The reply
 * is stored as two texts in its round and changes nothing else.
 */
export const takeReply = handler<
  { attempt: number; reply: string; problem: string },
  State
>(({ attempt, reply, problem }, s) => {
  const round = s.asked;
  if (round === undefined || attempt !== s.attempt) return;
  s.asked = undefined;
  const { feedback, next } = readReply(reply);
  if (feedback === "") {
    // Earlier feedback stays when a later request fails.
    round.problem = problem === "" ? "Empty" : problem;
    return;
  }
  round.feedback = feedback;
  round.next = next === round.question ? "" : next;
});

/** Puts a question on the card: an earlier one, or the one of the model. */
export const choose = handler<{ talk: Talk; question: string }, State>(
  ({ talk, question }) => {
    talk.question = question.slice(0, LONGEST_QUESTION);
  },
);

/**
 * Takes another question from the list. `instead` is the one that the page
 * showed, so a press that was sent twice skips one question and not two.
 */
export const fromList = handler<{ talk: Talk; instead: string }, State>(
  ({ talk, instead }, s) => {
    const asked = roundsOf(s, talk).map((round) => round.question);
    talk.question = starterAfter(talk.kind, asked, instead);
  },
);

/** If the model is reading this round, the page no longer waits for it. */
export const removeRound = handler<{ round: Round }, State>(({ round }, s) => {
  round.talk.question = questionNow(s, round.talk);
  s.rounds.remove(round);
});

export const showMore = handler<void, State>((_, s) => {
  s.shown += 10;
});
