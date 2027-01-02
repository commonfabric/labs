/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Stands in for the profile that a person's home offers, for the tests of the
 * examples that use `../people.ts`. Pass it as the input `profile`, and give it
 * a name with `rename`. After `hide`, only its person and the `friends` can read
 * the name, as in a profile that somebody shares with a few people.
 */

import {
  type AnyOf,
  type BlobRef,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  pattern,
  type PatternState,
  type Principal,
  type RepresentsCurrentUser,
  type RequiresOwner,
  type UserRole,
} from "@commonfabric/pattern-language";

interface Card {
  /** The server accepts only the principal of the person who writes this. */
  principal: RepresentsCurrentUser<Principal>;

  displayName: string;
  isHidden: boolean;
  hiddenName?: Confidential<
    string,
    readonly [
      AnyOf<
        readonly [{
          type: "https://commonfabric.org/cfc/atom/User";
          subject: CurrentPrincipal;
        }, UserRole<"friends">]
      >,
    ]
  >;

  /** Never set, but a wish takes only a profile that has this field. */
  picture?: BlobRef;
}

interface State {
  /**
   * Who can read the name after `hide` too. A test can leave it out. A server
   * creates an instance only with a list, such as `friends: []`.
   */
  friends: Default<Principal[], []>;

  cards: Default<Card[], []>;
}

const rename = handler<RequiresOwner<{ displayName: string }>, State>(
  ({ displayName }, s, { issuer }) => {
    for (const card of [...s.cards]) s.cards.remove(card);
    s.cards.push({ principal: issuer, displayName, isHidden: false });
  },
);

const hide = handler<RequiresOwner<void>, State>((_, s) => {
  for (const card of s.cards) {
    card.hiddenName = card.displayName;
    card.isHidden = true;
  }
});

export default pattern((s: PatternState<State>) => {
  const card = s.cards.at(0);
  return {
    profile: card === undefined ? undefined : {
      principal: card.principal,
      displayName: card.isHidden ? card.hiddenName ?? "" : card.displayName,
      picture: card.picture,
    },
    rename: rename(s),
    hide: hide(s),
  };
});
