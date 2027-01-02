/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** A page and a story of any length, which a test cannot write itself. */

import { pattern, type PatternState } from "@commonfabric/pattern-language";
import { fits, storySoFar } from "./story.ts";

export const LongStory = pattern((
  s: PatternState<{ length: number; pagesTonight: number }>,
) => {
  const page = "x".repeat(s.length);
  const sent = storySoFar(
    "Pim",
    "fox",
    "small",
    [page, "Pim yawned."],
    s.pagesTonight,
  );
  return {
    fits: fits(page),
    sentLength: sent.length,
    endsWithLastPage: sent.endsWith("Pim yawned."),
    asksForQuietEnd: sent.includes("Pim gets sleepy"),
  };
});
