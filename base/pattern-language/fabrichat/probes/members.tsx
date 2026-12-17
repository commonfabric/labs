// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Checks a single boundary of the FabriChat composition contract. */

// deno-lint-ignore cf-package/no-self-import -- Exercise the public authoring surface.
import {
  type Members,
  pattern,
  type PatternState,
  type Verb,
} from "@commonfabric/pattern-language";

interface Card {
  title: string;
  open: Verb<{ expanded: boolean }>;
}

export const Catalog = pattern((s: PatternState<{ cards: Members<Card> }>) => ({
  cards: s.cards,
}));
