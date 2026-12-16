// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/**
 * Exercises Home's inbox rules with a view the test language can read: Home's
 * own `activeOffers` carries each row's reference, which tests cannot project.
 */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import {
  blockSender,
  dismissOffer,
  latest,
  offer,
  pruneOffers,
  unblockSender,
  withinCap,
} from "./inbox.ts";
import { acceptOffer, type HomeInput } from "./model.ts";

type Inbox = Pick<
  HomeInput,
  "owner" | "blocked" | "offers" | "choices" | "spaces" | "protocolRuns"
>;

export const InboxFixture = pattern((state: PatternState<Inbox>, {
  viewer,
}) => {
  const latestOffers = state.offers.filter((row) =>
    viewer === state.owner &&
    latest(row, state.offers, state.choices, state.blocked)
  );
  const open = latestOffers.filter((row) => withinCap(row, latestOffers));
  return {
    open,
    // Keep a reference available to simulate accepting a stale listing.
    deliveries: state.offers.filter(() => viewer === state.owner),
    joins: state.protocolRuns.filter((r) =>
      viewer === state.owner && r.kind === "join"
    ).length,
    acceptOffer: acceptOffer(state),
    listed: open.map((row) => ({
      fromName: row.fromName,
      fromPrincipal: row.fromPrincipal,
      fromOwner: row.fromPrincipal === state.owner,
      id: row.id,
      title: row.title,
    })),
    blockedSenders: state.blocked.filter(() =>
      viewer === state.owner
    ).map((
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
