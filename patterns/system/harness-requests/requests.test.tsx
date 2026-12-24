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

/** A worker reads the count of a request that it runs. */
export const counts = test("shows the counts of open requests", (t) => {
  const worker = t.owner("Worker");
  const queue = HarnessRequests({
    requests: [
      {
        requestId: "counted",
        requester: worker,
        prompt: "hello",
        hops: 3,
        claimants: [],
        status: "pending",
        leaseUntil: 0,
        claimedAt: 0,
        result: "",
      },
      {
        requestId: "waiting",
        requester: worker,
        prompt: "hello",
        hops: 4,
        claimants: [],
        status: "pending",
        leaseUntil: 0,
        claimedAt: 0,
        result: "",
      },
      {
        requestId: "uncounted",
        requester: worker,
        prompt: "hello",
        claimants: [],
        status: "pending",
        leaseUntil: 0,
        claimedAt: 0,
        result: "",
      },
    ],
  });
  return [
    worker.sends(queue.claim, { requestId: "counted" }),
    worker.sees(queue.hops, [
      { requestId: "counted", hops: 3 },
      { requestId: "waiting", hops: 4 },
    ]),
    worker.sends(queue.recordResult, { requestId: "counted", result: "done" }),
    worker.sees(queue.hops, [{ requestId: "waiting", hops: 4 }]),
  ];
});

/** The requester alone ends a request, whether or not a worker holds it. */
export const cancel = test("cancels queued and claimed requests", (t) => {
  const worker = t.owner("Worker");
  const requester = t.writer("Requester");
  const other = t.writer("Other");
  const queue = HarnessRequests({
    requests: [
      {
        requestId: "queued",
        requester,
        prompt: "hello",
        progress: true,
        claimants: [],
        status: "pending",
        leaseUntil: 0,
        claimedAt: 0,
        result: "",
      },
      {
        requestId: "running",
        requester,
        prompt: "hello",
        progress: true,
        claimants: [],
        status: "pending",
        leaseUntil: 0,
        claimedAt: 0,
        result: "",
      },
    ],
  });
  return [
    worker.sends(queue.claim, { requestId: "running", leaseMs: 1000 }),
    worker.sends(queue.cancel, { requestId: "queued" }).refused("handler"),
    other.sends(queue.cancel, { requestId: "running" }).refused("handler"),
    requester.sends(queue.cancel, { requestId: "none" }).refused("handler"),
    requester.sends(queue.cancel, { requestId: "queued" }),
    requester.sends(queue.cancel, { requestId: "running" }),
    requester.sees(queue.requests, [
      { requestId: "queued", status: "canceled" },
      { requestId: "running", status: "canceled" },
    ]),
    requester.sends(queue.cancel, { requestId: "queued" }).refused("handler"),
    worker.sends(queue.claim, { requestId: "queued" }).refused("handler"),
    worker.sends(queue.renew, { requestId: "running" }).refused("handler"),
    worker.sends(queue.reportProgress, { requestId: "running", message: "x" })
      .refused("handler"),
    worker.sends(queue.recordResult, { requestId: "running", result: "late" })
      .refused("handler"),
    wait(1000),
    worker.sends(queue.claim, { requestId: "running" }).refused("handler"),
  ];
});

/** A recorded result stands, and an expired lease can still be canceled. */
export const lateCancel = test("orders cancel, result and expiry", (t) => {
  const worker = t.owner("Worker");
  const requester = t.writer("Requester");
  const queue = HarnessRequests({
    requests: [
      {
        requestId: "queued",
        requester,
        prompt: "hello",
        progress: true,
        claimants: [],
        status: "pending",
        leaseUntil: 0,
        claimedAt: 0,
        result: "",
      },
      {
        requestId: "running",
        requester,
        prompt: "hello",
        progress: true,
        claimants: [],
        status: "pending",
        leaseUntil: 0,
        claimedAt: 0,
        result: "",
      },
    ],
  });
  return [
    worker.sends(queue.claim, { requestId: "queued" }),
    worker.sends(queue.recordResult, { requestId: "queued", result: "done" }),
    requester.sends(queue.cancel, { requestId: "queued" }).refused("handler"),
    worker.sends(queue.claim, { requestId: "running", leaseMs: 1000 }),
    wait(1000),
    requester.sends(queue.cancel, { requestId: "running" }),
    worker.sends(queue.claim, { requestId: "running" }).refused("handler"),
    requester.sees(queue.requests, [
      { status: "completed", result: "done" },
      { status: "canceled", result: "" },
    ]),
  ];
});

/** Removal deletes only the requester's own ended requests. */
export const remove = test("removes ended requests", (t) => {
  const worker = t.owner("Worker");
  const requester = t.writer("Requester");
  const queue = HarnessRequests({
    requests: [
      {
        requestId: "queued",
        requester,
        prompt: "hello",
        progress: true,
        claimants: [],
        status: "pending",
        leaseUntil: 0,
        claimedAt: 0,
        result: "",
      },
      {
        requestId: "running",
        requester,
        prompt: "hello",
        progress: true,
        claimants: [],
        status: "pending",
        leaseUntil: 0,
        claimedAt: 0,
        result: "",
      },
    ],
  });
  return [
    requester.sends(queue.remove, { requestId: "queued" }).refused("handler"),
    worker.sends(queue.claim, { requestId: "running" }),
    requester.sends(queue.remove, { requestId: "running" }).refused("handler"),
    worker.sends(queue.recordResult, { requestId: "running", result: "done" }),
    requester.sends(queue.cancel, { requestId: "queued" }),
    worker.sends(queue.remove, { requestId: "queued" }).refused("handler"),
    requester.sends(queue.remove, { requestId: "queued" }),
    requester.sees(queue.requests, [{ requestId: "running" }]),
    requester.sends(queue.remove, { requestId: "running" }),
    requester.sees(queue.requests, []),
    requester.sends(queue.remove, { requestId: "running" }).refused("handler"),
  ];
});
