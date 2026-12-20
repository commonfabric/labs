// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Checks a single boundary of the FabriChat composition contract. */

// deno-lint-ignore cf-package/no-self-import -- Exercise the public authoring surface.
import {
  type Confidential,
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

interface Card {
  body: { kind: "note"; text: string } | { kind: "poll"; votes: number };
}

interface Tray {
  cards: Confidential<
    Default<Card[], []>,
    readonly [
      {
        type: "https://commonfabric.org/cfc/atom/User";
        subject: "did:key:alice";
      },
    ]
  >;
  publicCount: Default<number, 0>;
}

const publish = handler<void, Tray>((_, s) => {
  s.publicCount = s.cards.length;
});

/** A private attachment count must stay private. */
export const Count = pattern((s: PatternState<Tray>) => ({
  publish: publish(s),
}));
