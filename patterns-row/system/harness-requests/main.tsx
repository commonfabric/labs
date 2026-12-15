// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Durable work shared by the server's harness connector and its workers. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type Principal,
  UI,
} from "@commonfabric/pattern-language";

interface Request {
  requestId: string;
  requester: Principal;
  prompt: string;
  claimants: { claimant: Principal; at: number }[];
  status: string;
  claimant?: Principal;
  leaseUntil: number;
  claimedAt: number;
  result: string;
}

interface Queue {
  requests: Default<Request[], []>;
}

interface Lease {
  requestId: string;
  leaseMs?: number;
}

const claim = handler<Lease, Queue>(
  ({ requestId, leaseMs }, state, { sessionKey, time }) => {
    const row = state.requests.find((r) => r.requestId === requestId);
    const lease = (leaseMs ?? 30000) / 1000;
    if (
      row === undefined || lease <= 0 ||
      (row.status !== "pending" &&
        !(row.status === "claimed" && time >= row.leaseUntil))
    ) throw new Error("Request unavailable");
    row.status = "claimed";
    row.claimant = sessionKey;
    row.claimants = [...row.claimants, { claimant: sessionKey, at: time }];
    row.claimedAt = time;
    row.leaseUntil = time + lease;
  },
);

const renew = handler<Lease, Queue>(
  ({ requestId, leaseMs }, state, { sessionKey, time }) => {
    const row = state.requests.find((r) => r.requestId === requestId);
    const lease = (leaseMs ?? 30000) / 1000;
    if (
      row === undefined || row.status !== "claimed" ||
      row.claimant !== sessionKey || time >= row.leaseUntil || lease <= 0
    ) throw new Error("Active claim required");
    row.leaseUntil = time + lease;
  },
);

const recordResult = handler<{ requestId: string; result: string }, Queue>(
  ({ requestId, result }, state, { sessionKey }) => {
    const row = state.requests.find((r) => r.requestId === requestId);
    if (
      row === undefined || row.status !== "claimed" ||
      row.claimant !== sessionKey
    ) throw new Error("Claim required");
    row.result = result;
    row.status = "completed";
  },
);

/** The connector inserts requests. Each worker signs with its own key. */
export const HarnessRequests = pattern((state: PatternState<Queue>) => ({
  requests: state.requests.map((r) => ({
    requestId: r.requestId,
    requester: r.requester,
    prompt: r.prompt,
    claimants: r.claimants,
    status: r.status,
    claimant: r.claimant,
    leaseUntil: r.leaseUntil,
    claimedAt: r.claimedAt,
    result: r.result,
  })),
  claim: claim(state),
  renew: renew(state),
  recordResult: recordResult(state),
  [UI]: (
    <section>
      <h2>Harness requests</h2>
      {state.requests.map((r) => <p>{r.requestId} · {r.status}</p>)}
    </section>
  ),
}));
