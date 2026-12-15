/** Two workers compete for one durable request. */
import { test } from "@commonfabric/pattern-language/test";
import { HarnessRequests } from "./main.tsx";

/** The first claimant alone can record one outcome. */
export const race = test("serializes claims and completion", (t) => {
  const first = t.owner("First");
  const second = t.writer("Second");
  const queue = HarnessRequests({
    requests: [{
      requestId: "r",
      prompt: "hello",
      status: "pending",
      worker: "",
      claimedAt: 0,
      result: "",
    }],
  });
  return [
    first.sends(queue.claim, { requestId: "r", worker: "first" }),
    second.sends(queue.claim, { requestId: "r", worker: "second" }).refused(
      "handler",
    ),
    second.sends(queue.recordResult, {
      requestId: "r",
      worker: "second",
      result: "wrong",
    }).refused("handler"),
    first.sends(queue.recordResult, {
      requestId: "r",
      worker: "first",
      result: "done",
    }),
    first.sends(queue.recordResult, {
      requestId: "r",
      worker: "first",
      result: "again",
    }).refused("handler"),
    second.sees(queue.requests, [{
      status: "completed",
      worker: "first",
      result: "done",
    }]),
  ];
});
