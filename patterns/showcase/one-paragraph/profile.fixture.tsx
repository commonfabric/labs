/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Profiles for tests: everybody finds the one that they made themselves. */

import {
  type BlobRef,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  type Principal,
  type RepresentsCurrentUser,
  UI,
} from "@commonfabric/pattern-language";

interface Card {
  principal: RepresentsCurrentUser<Principal>;
  displayName: string;
  picture?: BlobRef;
}

interface State {
  cards: PerSpace<Default<Card[], []>>;
}

const rename = handler<{ displayName: string }, State>(
  ({ displayName }, s, { issuer }) => {
    s.cards.push({ principal: issuer, displayName });
  },
);

export default pattern((s: PatternState<State>, { viewer }) => {
  const card = s.cards.find((one) => one.principal === viewer);
  return {
    profile: card === undefined ? undefined : {
      principal: card.principal,
      displayName: card.displayName,
      picture: card.picture,
    },
    rename: rename(s),
    [UI]: <p>{card === undefined ? "No profile" : card.displayName}</p>,
  };
});
