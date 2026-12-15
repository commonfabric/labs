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
      prompt: "hello",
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
    first.sends(queue.recordResult, { requestId: "r", result: "stale" })
      .refused("handler"),
    second.sends(queue.renew, { requestId: "r" }),
    second.sends(queue.recordResult, { requestId: "r", result: "done" }),
    second.sends(queue.recordResult, { requestId: "r", result: "again" })
      .refused("handler"),
    first.sees(queue.requests, [{ status: "completed", result: "done" }]),
  ];
});
