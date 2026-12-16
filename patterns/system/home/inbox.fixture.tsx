// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/**
 * Exercises Home's inbox rules with a view the test language can read: Home's
 * own `activeOffers` carries each row's reference, which tests cannot project.
 */

import {
  pattern,
  type PatternState,
  type Principal,
  UI,
} from "@commonfabric/pattern-language";

import {
  blockSender,
  dismissOffer,
  type InboxState,
  listed,
  offer,
  pruneOffers,
  unblockSender,
} from "./inbox.ts";

interface Inbox extends InboxState {
  owner: Principal;
}

export const InboxFixture = pattern((state: PatternState<Inbox>, {
  viewer,
}) => {
  const open = state.offers.filter((row) =>
    viewer === state.owner &&
    listed(row, state.offers, state.choices, state.blocked)
  );
  return {
    open,
    listed: open.map((row) => ({
      fromName: row.fromName,
      fromPrincipal: row.fromPrincipal,
      fromOwner: row.fromPrincipal === state.owner,
      id: row.id,
      title: row.title,
    })),
    blockedSenders: state.blocked.filter(() => viewer === state.owner).map((
      row,
    ) => ({ who: row.who })),
    offer: offer(state),
    dismissOffer: dismissOffer(state),
    blockSender: blockSender(state),
    unblockSender: unblockSender(state),
    pruneOffers: pruneOffers(state),
    [UI]: <p>{open.length} offers</p>,
  };
});
