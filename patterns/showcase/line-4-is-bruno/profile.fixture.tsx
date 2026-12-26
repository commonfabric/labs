/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The profile of whoever signs it, for tests. */

import {
  type BlobRef,
  type Default,
  handler,
  type MaxConfidentiality,
  pattern,
  type PatternState,
  type Principal,
  principalOf,
  type RepresentsCurrentUser,
  UI,
} from "@commonfabric/pattern-language";

interface Card {
  principal: RepresentsCurrentUser<Principal>;
  displayName: string;
  picture?: BlobRef;
}

interface State {
  cards: MaxConfidentiality<Default<Card[], []>, readonly []>;
}

const sign = handler<{ displayName: string }, State>(
  ({ displayName }, s, { issuer }) => {
    for (const card of s.cards.slice()) s.cards.remove(card);
    s.cards.push({ principal: issuer, displayName });
  },
);

export const ProfileFixture = pattern((s: PatternState<State>) => {
  const card = s.cards.find((row) =>
    principalOf(row.principal, "represents-principal") === row.principal
  );
  return {
    profile: card === undefined ? undefined : {
      principal: card.principal,
      displayName: card.displayName,
      picture: card.picture,
    },
    sign: sign(s),
    [UI]: <p>{card?.displayName ?? "No profile"}</p>,
  };
});
