---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Local implementation decisions and evidence for the next storage and vote work on the playable fork of pull request 10481."
---

# Batching votes on the compiled row fork

The [playable workload trial](2026-12-10-compiled-row-playable-workloads.md)
established that one gesture could change all three screens. Each submission
paid for its own SQLite transaction. The next trial took the batch work in
M2.3 and the generated meaning tests in M3.1. It kept the interactive poll's
four plan files and their persisted digests intact.

## What changed and why

- **Define what has already queued.** A dedicated writer drains available
  events without waiting to fill a batch. It takes at most 128 per drain and
  splits consecutive events at a workload or private-space boundary. This
  keeps arrival order for each space. The bound limits a drain to 4 MiB of
  HTTP request bodies. A full queue returns a retryable response. One synthetic
  database still backs all four workloads. Per-space scheduling, fairness
  under sustained load, a durable ingress identity and a fuel bound remain open.
- **Run each handler on its predecessor's changes.** SQLite's uncommitted
  rows serve as the batch overlay. The evaluator returns patches only after
  its checks pass. A refusal keeps its own receipt, and later events can still
  succeed. Once the transaction commits, the host releases receipts and one
  change notice for that space. This implementation still reads the partition
  and recomputes the view for each event. The planned in-memory column store
  and lock-free durable roots need separate work.
- **Record what changed.** A batch row records each newly decided actor and
  request ID and the first prior value of each touched relation row. A new
  row uses a null prior value. The evaluator coalesces repeated writes within
  an event and omits a row restored to its entering value. A no-op event has
  a receipt but leaves the view revision unchanged. Earlier databases have
  a history baseline at installation. Epoch fencing, generations, partitions'
  positions, policy records and historical reads are still open.
- **Recover at the transaction boundary.** A test injected a failure after
  rows had been modified, while writing the second receipt. Both submissions
  received an error. A separate connection saw the original rows, no new
  receipts and no batch record. An observer received no notification. Exact
  retry then succeeded. An injected Rust panic rolled back a pending SQLite
  transaction, and the next operation opened a new connection. The specification's
  automated single-event replay and quarantine after a repeated deterministic
  panic remain open.
- **Count commits at SQLite.** One hundred Topic filings prepared in the
  production writer's queue generated one SQLite commit callback, one log row
  and one subscriber notice. Processing the same inputs singly produced 100
  of each. Both paths produced the same ordered outcomes, final relation rows,
  receipts and revision 100. The batched counter's prior value was zero, and
  all 100 topic rows had an absent prior. Callback counts measure transaction
  commits. Physical sync calls, controller persistence and power cuts require
  different instruments.
- **Check an exact replay inside a vote burst.** The mixed 100-envelope poll
  used ten joined voters. It included a repeated event and an unjoined actor's
  refusal. A serial replay originally caused SQLite to invoke the commit hook
  for an empty immediate transaction. The writer now rolls back an empty batch
  and still delivers the stored outcomes. The mixed burst used one commit
  callback versus 99 sequentially. Replaying the accepted and refused
  receipts after reopen produced zero callbacks.
- **Use independent voting expectations.** The generated HTTP checker folds
  accepted gestures into its own voter-by-option model. Ten voters and ten
  options exercised cast, recast, toggle, join, late reads by a third viewer,
  spoofed caller input, refusal before joining and replay through restart. A
  second option after restart retained the first mark. Seeds 10481 and 17
  passed. The private-label paired-worlds, revocation and voter departure
  cases require additional plan and authority semantics.
- **Test both sides of an observation.** The Topics checker files 51 topics
  and demands exactly numbers 51 through 2. A temporary mutation retaining
  51 rows failed. The negative checks distinguish denied write authority from
  a plan precondition and exercise specific predicates by changing their inputs.
  Plans retain uniform errors where callers share an observation boundary.
  The unchanged Topics projection omits authorship, so some displayed reference
  controls can still be refused by the server.
- **Test browser recovery at the socket.** An installed Wasm handler predicted
  a recast while its request was held. A real receipt conflict returned 409.
  All three browsers retained the original tally and revision. Losing a
  committed response still offered an exact-ID retry. Direct reload of a
  personal room recovered its name, and another actor's request for that room
  stayed denied. The client keeps a persistent status region for announcements.
  The smoke ran with pinned Chromium. Manual screen-reader behavior was
  unmeasured.
- **Separate native and browser build budgets.** The native server uses the
  standard release profile. The browser has its own size-optimized profile.
  Four alternating local rounds, each with 25 warmups and 500 reads over 128
  stored Topics, gave medians of the round medians of 441 µs for standard
  release and 436 µs for the prior profile. This workload showed no clear
  speed improvement. The WebAssembly artifact measured 119,441 gzip bytes.
  CORE-17 requires owner approval before core implementation. The 250,000-byte
  local regression guard has provisional status. The milestone gates remain
  open.

The [server tests](../../../runtime/core/server/src/store/batch_tests.rs),
[generated vote checker](../../../runtime/core/server/tests/lunch_poll_generated.py)
and [Chromium smoke](../../../runtime/row-client/test/smoke.cjs) are repeatable
from this checkout. The GitHub Rust lane runs native and Wasm tests, the HTTP
restart checks, the generated vote sequence and the pinned browser smoke.
