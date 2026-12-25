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
  promptParts?: string;
  readCeiling?: string;
  inputs?: string;
  tools?: string;
  profile?: string;
  resultSchema?: string;
  progress?: boolean;
  /**
   * How many events of rules lead from an act of a person to this request. The
   * worker states it when it opens the sessions of the run.
   */
  hops?: number;
  milestone?: { message: string; sequence: number; time: number };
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
    row.milestone = undefined;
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

function milestone(
  row: Request,
  sessionKey: Principal,
  time: number,
  message: string,
) {
  if (
    row.status !== "claimed" ||
    row.claimant !== sessionKey || time >= row.leaseUntil ||
    row.progress !== true
  ) throw new Error("Active progress claim required");
  const sequence = (row.milestone?.sequence ?? 0) + 1;
  return { message, sequence, time };
}

interface Progress {
  requestId: string;
  message: string;
}

const recordProgress = handler<Progress, Queue>(
  ({ requestId, message }, state, { sessionKey, time }) => {
    const row = state.requests.find((r) => r.requestId === requestId);
    if (row === undefined) throw new Error("Request unavailable");
    row.milestone = milestone(row, sessionKey, time, message);
  },
);

const reportProgress = handler<Progress, Queue>(
  ({ requestId, message }, state, { sessionKey, time }) => {
    const row = state.requests.find((r) => r.requestId === requestId);
    if (row === undefined) throw new Error("Request unavailable");
    row.milestone = milestone(row, sessionKey, time, message);
  },
);

const recordResult = handler<{ requestId: string; result: string }, Queue>(
  ({ requestId, result }, state, { sessionKey, time }) => {
    const row = state.requests.find((r) => r.requestId === requestId);
    if (
      row === undefined || row.status !== "claimed" ||
      row.claimant !== sessionKey || time >= row.leaseUntil
    ) throw new Error("Claim required");
    row.result = result;
    row.status = "completed";
  },
);

/** Finds a request for the person who made it. */
function own(row: Request | undefined, issuer: Principal): Request {
  if (row === undefined || row.requester !== issuer) {
    throw new Error("Only the requester can end or remove a request.");
  }
  return row;
}

/** Ends a waiting or claimed request. The claimant then loses its claim. */
const cancel = handler<{ requestId: string }, Queue>(
  ({ requestId }, state, { issuer }) => {
    const row = own(
      state.requests.find((r) => r.requestId === requestId),
      issuer,
    );
    if (row.status !== "pending" && row.status !== "claimed") {
      throw new Error("The request has already ended.");
    }
    row.status = "canceled";
  },
);

/** Deletes a request that has ended, with its prompt and its result. */
const remove = handler<{ requestId: string }, Queue>(
  ({ requestId }, state, { issuer }) => {
    const row = own(
      state.requests.find((r) => r.requestId === requestId),
      issuer,
    );
    if (row.status !== "completed" && row.status !== "canceled") {
      throw new Error("Cancel the request before removing it.");
    }
    state.requests.remove(row);
  },
);

/** The connector inserts requests. Each worker signs with its own key. */
export const HarnessRequests = pattern((state: PatternState<Queue>) => ({
  requests: state.requests.map((r) => ({
    requestId: r.requestId,
    requester: r.requester,
    prompt: r.prompt,
    promptParts: r.promptParts,
    readCeiling: r.readCeiling,
    inputs: r.inputs,
    profile: r.profile,
    progress: r.progress,
    resultSchema: r.resultSchema,
    tools: r.tools,
    milestone: r.milestone,
    claimants: r.claimants,
    status: r.status,
    claimant: r.claimant,
    leaseUntil: r.leaseUntil,
    claimedAt: r.claimedAt,
    result: r.result,
  })),
  // Apart from the requests, because a worker accepts only a request that has
  // the fields it knows. It reads one request and no field that a result labels,
  // so a worker can read it wherever it can claim the request.
  hops: (requestId: string) =>
    state.requests.find((r) => r.requestId === requestId)?.hops ?? 0,
  claim: claim(state),
  renew: renew(state),
  reportProgress: reportProgress(state),
  recordProgress: recordProgress(state),
  recordResult: recordResult(state),
  cancel: cancel(state),
  remove: remove(state),
  [UI]: (
    <section>
      <h2>Harness requests</h2>
      {state.requests.map((r) => <p>{r.requestId} · {r.status}</p>)}
    </section>
  ),
}));
