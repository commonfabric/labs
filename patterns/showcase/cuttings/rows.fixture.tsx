/** @jsxImportSource @commonfabric/pattern-language */

/** For tests: gives out the rows of a plant that its page keeps to itself. */

import { pattern, type PatternState } from "@commonfabric/pattern-language";

import { ask, cutFor, offer, uncut } from "./handlers.ts";
import type { Plant } from "./schemas.ts";

export default pattern((s: PatternState<Plant>) => ({
  asks: s.asks,
  cuts: s.cuts,
  letters: s.letters,
  offer: offer(s),
  ask: ask(s),
  cutFor: cutFor(s),
  uncut: uncut(s),
}));
