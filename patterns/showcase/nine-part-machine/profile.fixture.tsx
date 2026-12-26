/** A profile for tests: a name that provably belongs to whoever set it. */

import {
  type BlobRef,
  type Default,
  handler,
  pattern,
  type PatternState,
  type Principal,
  type RepresentsCurrentUser,
  type RequiresOwner,
  UI,
} from "@commonfabric/pattern-language";

interface Card {
  principal: RepresentsCurrentUser<Principal>;
  displayName: string;
  picture?: BlobRef;
}

type State = { cards: Default<Card[], []> };

const rename = handler<RequiresOwner<{ displayName: string }>, State>(
  ({ displayName }, s, { issuer }) => {
    for (const card of s.cards.slice()) s.cards.remove(card);
    s.cards.push({ principal: issuer, displayName });
  },
);

export default pattern((s: PatternState<State>) => {
  const card = s.cards.at(0);
  return {
    profile: card === undefined ? undefined : {
      principal: card.principal,
      displayName: card.displayName,

      // Left out, the readers of a profile would see none at all.
      picture: card.picture,
    },
    rename: rename(s),
    [UI]: <p>{card === undefined ? "No profile" : card.displayName}</p>,
  };
});
