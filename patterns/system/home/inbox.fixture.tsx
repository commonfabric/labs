// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/**
 * Exercises Home's inbox rules with a view the test language can read: Home's
 * own `activeOffers` carries each row's reference, which tests cannot project.
 */

import {
  type AdmitsSender,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

import {
  blockSender,
  dismissOffer,
  listedOffers,
  type Offer,
  offer,
  pruneOffers,
  unblockSender,
} from "./inbox.ts";
import { acceptOffer, type HomeInput } from "./model.ts";

type Inbox = Pick<
  HomeInput,
  "owner" | "blocked" | "offers" | "choices" | "spaces" | "protocolRuns"
>;

/** Seeds deliveries from one real test principal without a step for each one. */
const deliver = handler<
  AdmitsSender<{ batches: string[] }>,
  Pick<Inbox, "offers">
>(
  ({ batches }, state, { issuer, time }) => {
    for (const batch of batches) {
      for (const id of batch.split(" ")) {
        state.offers.push({
          fromPrincipal: issuer,
          fromName: "",
          id,
          did: "did:key:a",
          instance: "root",
          invitationId: "",
          note: "",
          title: id,
          receivedAt: time,
        });
      }
    }
  },
);

export const InboxFixture = pattern((state: PatternState<Inbox>, {
  viewer,
}) => {
  const listed = viewer === state.owner
    ? new Set(listedOffers(state.offers, state.choices, state.blocked))
    : new Set<Offer>();
  const open = viewer === state.owner
    ? state.offers.filter((row) => listed.has(row))
    : [];
  return {
    open,
    // Keep a reference available to simulate accepting a stale listing.
    deliveries: viewer === state.owner ? state.offers : [],
    joins: viewer === state.owner
      ? state.protocolRuns.filter((r) => r.kind === "join").length
      : 0,
    acceptOffer: acceptOffer(state),
    listed: open.map((row) => ({
      fromName: row.fromName,
      fromPrincipal: row.fromPrincipal,
      fromOwner: row.fromPrincipal === state.owner,
      id: row.id,
      title: row.title,
    })),
    blockedSenders: viewer === state.owner
      ? state.blocked.map((row) => ({ who: row.who }))
      : [],
    offer: offer(state),
    deliver: deliver(state),
    dismissOffer: dismissOffer(state),
    blockSender: blockSender(state),
    unblockSender: unblockSender(state),
    pruneOffers: pruneOffers(state),
    [UI]: <p>{open.length} offers</p>,
  };
});
