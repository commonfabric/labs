/** Decisions belong to the owner and settle only once. */

import { test } from "@commonfabric/pattern-language/test";
import { Proposals } from "./main.tsx";

/** Hides proposals from other writers and preserves the first decision. */
export const decisions = test("settles a pending proposal once", (t) => {
  const owner = t.owner("Owner");
  const other = t.writer("Other");
  const inbox = Proposals({ owner });
  return [
    owner.sends(inbox.propose, {
      proposalId: "p",
      target: "bakery",
      verb: "order",
      args: "{}",
      summary: "Order",
      delegate: "agent",
    }),
    owner.sees(inbox.proposals, [{ status: "pending" }]),
    other.sees(inbox.proposals, []),
    other.sends(inbox.approve, { proposalId: "p", settlement: "a" }).refused(
      "handler",
    ),
    owner.sends(inbox.reject, { proposalId: "p", settlement: "b" }),
    owner.sends(inbox.approve, { proposalId: "p", settlement: "c" }).refused(
      "handler",
    ),
    owner.sees(inbox.proposals, [{ status: "rejected", settlement: "b" }]),
  ];
});
