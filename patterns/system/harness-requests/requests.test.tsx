/** Two workers compete for one durable request. */
import { test, wait } from "@commonfabric/pattern-language/test";
import { HarnessRequests } from "./main.tsx";

/** The current claimant alone can record one outcome. */
export const race = test("serializes claims and completion", (t) => {
  const first = t.owner("First");
  const second = t.writer("Second");
  const queue = HarnessRequests({
    requests: [{
      requestId: "r",
      requester: first,
      prompt: "hello",
      progress: true,
      claimants: [],
      status: "pending",
      leaseUntil: 0,
      claimedAt: 0,
      result: "",
    }],
  });
  return [
    first.sends(queue.claim, { requestId: "r", leaseMs: 1000 }),
    second.sees(queue.requests, [{ status: "claimed" }]),
    second.sends(queue.claim, { requestId: "r" }).refused("handler"),
    second.sends(queue.reportProgress, { requestId: "r", message: "stale" })
      .refused("handler"),
    first.sends(queue.reportProgress, { requestId: "r", message: "begin" }),
    first.sends(queue.reportProgress, { requestId: "r", message: "middle" }),
    first.sees(queue.requests, [{
      milestone: { sequence: 2, message: "middle" },
    }]),
    second.sends(queue.renew, { requestId: "r" }).refused("handler"),
    second.sends(queue.recordResult, { requestId: "r", result: "wrong" })
      .refused("handler"),
    first.sends(queue.renew, { requestId: "r", leaseMs: 2000 }),
    wait(1000),
    second.sends(queue.claim, { requestId: "r" }).refused("handler"),
    wait(1000),
    first.sends(queue.renew, { requestId: "r" }).refused("handler"),
    second.sends(queue.claim, { requestId: "r" }),
    first.sends(queue.renew, { requestId: "r" }).refused("handler"),
    first.sends(queue.reportProgress, { requestId: "r", message: "late" })
      .refused("handler"),
    second.sends(queue.reportProgress, { requestId: "r", message: "working" }),
    first.sends(queue.recordResult, { requestId: "r", result: "stale" })
      .refused("handler"),
    second.sends(queue.renew, { requestId: "r" }),
    second.sends(queue.recordResult, { requestId: "r", result: "done" }),
    second.sends(queue.recordResult, { requestId: "r", result: "again" })
      .refused("handler"),
    first.sees(
      queue.requests,
      [{ milestone: { message: "working", sequence: 1 } }],
    ),
    first.sees(queue.requests, [{ status: "completed", result: "done" }]),
    first.sees(queue.requests, (rows) =>
      rows[0].claimants.length === 2 &&
      rows[0].claimants[0].claimant === rows[0].requester &&
      rows[0].claimants[1].claimant === rows[0].claimant &&
      rows[0].claimants[0].at < rows[0].claimants[1].at),
  ];
});
