/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Stands in for the profile that a person's home offers, for the tests of the
 * examples that use `../people.ts`. Pass it as the input `profile`, and give it
 * a name with `rename`.
 */

import {
  type BlobRef,
  type Default,
  handler,
  pattern,
  type PatternState,
  type Principal,
  type RepresentsCurrentUser,
  type RequiresOwner,
} from "@commonfabric/pattern-language";

interface Card {
  /** The server accepts only the principal of the person who writes this. */
  principal: RepresentsCurrentUser<Principal>;

  displayName: string;

  /** Never set, but a wish takes only a profile that has this field. */
  picture?: BlobRef;
}

interface State {
  cards: Default<Card[], []>;
}

const rename = handler<RequiresOwner<{ displayName: string }>, State>(
  ({ displayName }, s, { issuer }) => {
    for (const card of [...s.cards]) s.cards.remove(card);
    s.cards.push({ principal: issuer, displayName });
  },
);

export default pattern((s: PatternState<State>) => {
  const card = s.cards.at(0);
  return {
    profile: card === undefined ? undefined : {
      principal: card.principal,
      displayName: card.displayName,
      picture: card.picture,
    },
    rename: rename(s),
  };
});
