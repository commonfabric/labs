/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** An answer of any length, which a test cannot write itself. */

import {
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";
import { answer, choose, start, type State } from "./actions.ts";

const writeLong = handler<{ length: number }, State>(({ length }, s) => {
  if (s.open !== undefined) s.open.draft = "x".repeat(length);
});

export const LongAnswer = pattern((s: PatternState<State>) => ({
  lengths: s.rounds.map((round) => round.answer.length),
  rounds: s.rounds,
  talks: s.talks,
  questions: s.talks.map((talk) => talk.question.length),
  draftLength: s.open?.draft.length,
  start: start(s),
  writeLong: writeLong(s),
  answer: answer(s),
  choose: choose(s),
}));
