// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Agent suggestions and the Home owner's decisions. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type Principal,
  UI,
} from "@commonfabric/pattern-language";

interface Proposal {
  proposalId: string;
  target: string;
  verb: string;
  args: string;
  summary: string;
  delegate: string;
  status: string;
  settlement: string;
  /**
   * The hash of the target's plan that the person was shown when they
   * approved.
   */
  plan: Default<string, "">;
  /**
   * The server's time of the last decision, in seconds, or 0 while the row is
   * pending.
   */
  decidedAt: Default<number, 0>;
}

interface Inbox {
  owner: Principal;
  proposals: Default<Proposal[], []>;
}

const propose = handler<
  {
    proposalId: string;
    target: string;
    verb: string;
    args: string;
    summary: string;
    delegate: string;
  },
  Inbox
>(
  (
    { proposalId, target, verb, args, summary, delegate },
    state,
    { issuer },
  ) => {
    if (
      issuer !== state.owner || proposalId === "" ||
      state.proposals.some((r) => r.proposalId === proposalId)
    ) throw new Error("Proposal unavailable");
    state.proposals.push({
      proposalId,
      target,
      verb,
      args,
      summary,
      delegate,
      status: "pending",
      settlement: "",
      plan: "",
      decidedAt: 0,
    });
  },
);

interface Decision {
  proposalId: string;
  settlement: string;
}

/** Names the target's plan, so an approval holds for what the person saw. */
const approve = handler<Decision & { plan: string }, Inbox>(
  ({ proposalId, settlement, plan }, state, { issuer, time }) => {
    const row = state.proposals.find((r) => r.proposalId === proposalId);
    if (
      issuer !== state.owner || row === undefined || row.status !== "pending" ||
      settlement === "" || plan === ""
    ) throw new Error("Pending proposal required");
    row.status = "approved";
    row.settlement = settlement;
    row.plan = plan;
    row.decidedAt = time;
  },
);

const reject = handler<Decision, Inbox>(
  ({ proposalId, settlement }, state, { issuer, time }) => {
    const row = state.proposals.find((r) => r.proposalId === proposalId);
    if (
      issuer !== state.owner || row === undefined || row.status !== "pending" ||
      settlement === ""
    ) throw new Error("Pending proposal required");
    row.status = "rejected";
    row.settlement = settlement;
    row.decidedAt = time;
  },
);

const expire = handler<Decision, Inbox>(
  ({ proposalId, settlement }, state, { issuer, time }) => {
    const row = state.proposals.find((r) => r.proposalId === proposalId);
    if (
      issuer !== state.owner || row === undefined || row.status !== "pending" ||
      settlement === ""
    ) throw new Error("Pending proposal required");
    row.status = "expired";
    row.settlement = settlement;
    row.decidedAt = time;
  },
);

/** Cancels the approval that has this settlement. */
const cancel = handler<Decision, Inbox>(
  ({ proposalId, settlement }, state, { issuer, time }) => {
    const row = state.proposals.find((r) => r.proposalId === proposalId);
    if (
      issuer !== state.owner || row === undefined ||
      row.status !== "approved" || row.settlement !== settlement
    ) throw new Error("Approved proposal required");
    row.status = "canceled";
    row.decidedAt = time;
  },
);

/** The owner and agents acting for that owner follow the same rows. */
export const Proposals = pattern((state: PatternState<Inbox>, { viewer }) => {
  const proposals = state.proposals.filter((_r) => viewer === state.owner);
  return {
    proposals: proposals.map((r) => ({
      proposalId: r.proposalId,
      target: r.target,
      verb: r.verb,
      args: r.args,
      summary: r.summary,
      delegate: r.delegate,
      status: r.status,
      settlement: r.settlement,
      plan: r.plan,
      decidedAt: r.decidedAt,
    })),
    propose: propose(state),
    approve: approve(state),
    reject: reject(state),
    expire: expire(state),
    cancel: cancel(state),
    [UI]: (
      <section>
        <h2>Agent proposals</h2>
        {proposals.map((r) => <p>{r.summary} · {r.status}</p>)}
      </section>
    ),
  };
});
