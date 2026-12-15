// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Durable work shared by the server's harness connector and its workers. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Request {
  requestId: string;
  prompt: string;
  status: string;
  worker: string;
  claimedAt: number;
  result: string;
}

interface Queue {
  requests: Default<Request[], []>;
}

const claim = handler<{ requestId: string; worker: string }, Queue>(
  ({ requestId, worker }, state, { time }) => {
    const row = state.requests.find((r) => r.requestId === requestId);
    if (row === undefined || row.status !== "pending" || worker === "") {
      throw new Error("Request unavailable");
    }
    row.status = "claimed";
    row.worker = worker;
    row.claimedAt = time;
  },
);

const recordResult = handler<
  { requestId: string; worker: string; result: string },
  Queue
>(
  ({ requestId, worker, result }, state) => {
    const row = state.requests.find((r) => r.requestId === requestId);
    if (
      row === undefined || row.status !== "claimed" || row.worker !== worker
    ) throw new Error("Claim required");
    row.result = result;
    row.status = "completed";
  },
);

/** The connector inserts requests. Each worker signs with its own key. */
export const HarnessRequests = pattern((state: PatternState<Queue>) => ({
  requests: state.requests.map((r) => ({
    requestId: r.requestId,
    prompt: r.prompt,
    status: r.status,
    worker: r.worker,
    claimedAt: r.claimedAt,
    result: r.result,
  })),
  claim: claim(state),
  recordResult: recordResult(state),
  [UI]: (
    <section>
      <h2>Harness requests</h2>
      {state.requests.map((r) => <p>{r.requestId} · {r.status}</p>)}
    </section>
  ),
}));
