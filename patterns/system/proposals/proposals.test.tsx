/** Decisions belong to the owner and settle only once. */

import { test, wait } from "@commonfabric/pattern-language/test";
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
    other.sends(inbox.approve, {
      proposalId: "p",
      settlement: "a",
      plan: "shown",
    }).refused("handler"),
    owner.sends(inbox.reject, { proposalId: "p", settlement: "b" }),
    owner.sends(inbox.approve, {
      proposalId: "p",
      settlement: "c",
      plan: "shown",
    }).refused("handler"),
    owner.sees(inbox.proposals, [{
      status: "rejected",
      settlement: "b",
      plan: "",
    }]),
  ];
});

/** An approval keeps the plan the person saw until it is withdrawn. */
export const approval = test("withdraws only the named approval", (t) => {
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
    owner.sends(inbox.cancel, { proposalId: "p", settlement: "a" }).refused(
      "handler",
    ),
    owner.sends(inbox.approve, { proposalId: "p", settlement: "a", plan: "" })
      .refused("handler"),
    wait({ hours: 1 }),
    owner.sends(inbox.approve, {
      proposalId: "p",
      settlement: "a",
      plan: "shown",
    }),
    owner.sees(inbox.proposals, [{
      status: "approved",
      settlement: "a",
      plan: "shown",
      // Seconds. The test clock starts at 1,700,000,000.
      decidedAt: 1_700_003_600,
    }]),
    other.sends(inbox.cancel, { proposalId: "p", settlement: "a" }).refused(
      "handler",
    ),
    owner.sends(inbox.cancel, { proposalId: "p", settlement: "b" }).refused(
      "handler",
    ),
    owner.sends(inbox.cancel, { proposalId: "p", settlement: "a" }),
    owner.sends(inbox.cancel, { proposalId: "p", settlement: "a" }).refused(
      "handler",
    ),
    owner.sees(inbox.proposals, [{
      status: "canceled",
      settlement: "a",
      plan: "shown",
    }]),
  ];
});
