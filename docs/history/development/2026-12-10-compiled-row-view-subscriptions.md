---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Implementation and verification of scoped view subscriptions following the local batch trial on the compiled row fork."
---

# Shipping scoped view changes to three browsers

The [batch trial](2026-12-10-compiled-row-batch-trial.md) coalesced changes
at commit. A watching browser still had to request its complete view whenever
it received a notice. We implemented the M3.5 recompute-and-compare path for
the existing four workloads.

| Decision | Observation and remaining gap |
| --- | --- |
| Register a watch under the store lock that reads the initial snapshot. | A commit between the first read and registration could otherwise be missed forever. The watch key includes the resolved space and personal-room scope. The host checks the session and the room directory on each read. Private-room and General watches have distinct keys. |
| Diff only data already authorized for that subscriber. | The diff inputs are the view and, for the public Lunch Poll fixture, authorized prediction state. This keeps two voters' own marks distinct. Comparing the entire store before filtering could disclose a hidden row's existence. Production clearance and revocation are outside the fixture. |
| Send a base revision with each change. | A receipt for an earlier edit can arrive after a remote update. Predictions and the last confirmed wire state have different lifetimes. The browser keeps a separate subscription baseline and restarts from a snapshot after losing its base. The server discards empty diffs and can skip intermediate revisions. |
| Use literal path components and a single splice for a growing list. | A message appended to 100 existing messages took 309 JSON bytes in one splice. The initial snapshot took 19,346 bytes. A recomputed snapshot after the append took 19,523 bytes. These counts use the SSE data payload, before transport framing or compression. A reorder in an equal-length window can still send multiple field replacements. |
| Deliver after commit on a shared 16 ms tick. | Each watch coalesces queued notifications while a subscriber rereads or waits. An idle subscriber has no timer. The bounded output buffer applies backpressure and a disconnected subscriber releases its watch. Viewer-class sharing and independently proved delivery-label checks remain open. There is no claim about measured paint latency. |
| Pin the CI environment together with the browser dependency. | The first hosted smoke failed during browser installation. Ubuntu's latest runner resolved to 26.04, for which the pinned Playwright 1.60 had no Chromium dependency manifest. The lane pins Ubuntu 24.04 and retains the same Playwright lockfile. |

Three independent browser sessions saw the poll converge through actual deltas.
Observers made zero full-view GETs for remote votes after subscribing. A
disconnected third voter recovered the latest snapshot. The predicted recast
that the server refused rolled back correctly. A private room opened only for
its owner, General remained shared, and a second chat message arrived without
resending the first. The independent HTTP consumer reconstructed each delivered
projection and compared it with a fresh authorized read.

The [protocol](../../../runtime/core/server/README.md#view-subscriptions),
[HTTP comparison](../../../runtime/core/server/tests/view_subscription.py)
and [browser smoke](../../../runtime/row-client/test/smoke.cjs) describe the
reproducible paths. The browser still renders full workload templates, the
native evaluator still scans the space, and each subscriber computes its
projection separately. M3's shared tally calculation, maintained views, and
the paired-worlds and loaded performance gates remain open.
