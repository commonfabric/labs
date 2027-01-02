/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** An answer of any length and many rounds, which a test cannot write itself. */

import {
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";
import { answer, choose, start, type State } from "./actions.ts";

const writeLong = handler<{ length: number }, State>(({ length }, s) => {
  const talk = s.open;
  if (talk === undefined) return;
  talk.draft = "x".repeat(length);
  talk.draftFor = "Tell me about yourself.";
});

const addRounds = handler<{ count: number }, State>(({ count }, s) => {
  const talk = s.open;
  if (talk === undefined) return;
  for (let n = 1; n <= count; n++) {
    s.rounds.push({
      talk,
      question: `Question ${n}?`,
      answer: "Short",
      nth: 1,
      time: 0,
      sent: "",
      feedback: "",
      next: "",
      problem: "",
    });
  }
});

/** The earlier questions that the model got with one answer. */
function earlierIn(sent: string): { first: string; count: number } {
  const lines = sent.split("\n").filter((line) => line.startsWith("- "));
  return { first: (lines[0] ?? "").slice(2), count: lines.length };
}

export const LongAnswer = pattern((s: PatternState<State>) => ({
  lengths: s.rounds.map((round) => round.answer.length),
  rounds: s.rounds,
  last: earlierIn(s.rounds.at(-1)?.sent ?? ""),
  talks: s.talks,
  questions: s.talks.map((talk) => talk.question.length),
  draftLength: s.open?.draft.length,
  start: start(s),
  writeLong: writeLong(s),
  addRounds: addRounds(s),
  answer: answer(s),
  choose: choose(s),
}));
