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
    });
  },
);

interface Decision {
  proposalId: string;
  settlement: string;
}

const approve = handler<Decision, Inbox>(
  ({ proposalId, settlement }, state, { issuer }) => {
    const row = state.proposals.find((r) => r.proposalId === proposalId);
    if (
      issuer !== state.owner || row === undefined || row.status !== "pending" ||
      settlement === ""
    ) throw new Error("Pending proposal required");
    row.status = "approved";
    row.settlement = settlement;
  },
);

const reject = handler<Decision, Inbox>(
  ({ proposalId, settlement }, state, { issuer }) => {
    const row = state.proposals.find((r) => r.proposalId === proposalId);
    if (
      issuer !== state.owner || row === undefined || row.status !== "pending" ||
      settlement === ""
    ) throw new Error("Pending proposal required");
    row.status = "rejected";
    row.settlement = settlement;
  },
);

const expire = handler<Decision, Inbox>(
  ({ proposalId, settlement }, state, { issuer }) => {
    const row = state.proposals.find((r) => r.proposalId === proposalId);
    if (
      issuer !== state.owner || row === undefined || row.status !== "pending" ||
      settlement === ""
    ) throw new Error("Pending proposal required");
    row.status = "expired";
    row.settlement = settlement;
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
    })),
    propose: propose(state),
    approve: approve(state),
    reject: reject(state),
    expire: expire(state),
    [UI]: (
      <section>
        <h2>Proposals of agents</h2>
        {proposals.map((r) => <p>{r.summary} · {r.status}</p>)}
      </section>
    ),
  };
});
