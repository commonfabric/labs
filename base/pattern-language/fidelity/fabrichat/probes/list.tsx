// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Checks a single boundary of the FabriChat composition contract. */

// deno-lint-ignore cf-package/no-self-import -- Exercise the public authoring surface.
import {
  type Members,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Card {
  title: string;
}

export const List = pattern((s: PatternState<{ cards: Members<Card> }>) => ({
  [UI]: (
    <section>
      {s.cards.map((card) => <article>{card.title}{card}</article>)}
    </section>
  ),
}));
