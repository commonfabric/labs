/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** A reply of any length, which a test cannot write itself. */

import { pattern, type PatternState } from "@commonfabric/pattern-language";
import { readReply } from "./rounds.ts";

/** Reads a reply that repeats a word, and whose last line repeats another. */
export const LongReply = pattern((
  s: PatternState<{ word: string; words: number; letters: number }>,
) => {
  const reply = `${s.word.repeat(s.words)}\n${"y".repeat(s.letters)}`;
  const read = readReply(reply);
  return {
    feedback: read.feedback.length,
    next: read.next.length,
  };
});
