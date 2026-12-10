---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Measured scope and limitations of shared view computation in the interactive compiled row fork."
---

# Sharing the Lunch Poll tally across readers

[Scoped output delivery](2026-12-10-compiled-row-view-subscriptions.md)
reduced the bytes sent to each viewer. It still recomputed the same ranking
for every subscriber. M3.5 calls for the shared tally to run once while each
person gets their own mark.

## Decisions and verification

- **Use the compiled expression to decide what can be shared.** The engine
  checks every branch of a top-level field for dependencies on the actor,
  arguments or event identity. A row filter or map inherits the dependencies
  of its input and nested expressions. Sharing is enabled only when the plan
  declares every row readable by an admitted actor. Future expression variants
  require an explicit classification. Restricted plans and private instances
  stay on the actor-specific host path.
- **Bind the read to the inputs that gave it meaning.** The prepared read owns
  the immutable snapshot and compiled plan and fixes the role. It refuses a
  role mismatch before evaluating. The host looks up the durable revision in a
  SQLite read transaction. A changed public commit releases its old snapshot,
  and reopening the connection clears the cache. An exact replay or a new
  no-op receipt keeps it warm. The number of cached spaces is bounded by the
  installed public workloads. A byte budget and parking inactive spaces
  remain open.
- **Count actual work and check observable results.** On the real Lunch Poll
  plan, counters around field evaluation recorded one ranking, one tally and
  three evaluations of own marks for three viewers at one revision. The three
  replies matched full fresh evaluation. A test tracing actual SQLite
  statements saw snapshot-load counts of 1, 0, 0 across readers, including
  after revision change and reopen. Private chat and Home used their own
  authorized reads. A foreign room lookup was denied and left General's warm
  entry intact.
- **Check the effect at the screen.** Four alternating runs used old, new, new
  and old native builds. Each fresh store had ten voters and three browser
  subscribers. Clients used matching browser assets and workload plans. Each
  run checked 66 turns across the three screens and 600 authorized direct
  reads. The timed sample per run was 60 recasts and 500 reads. Median time
  to the last correct browser was 15.5 and 16.0 ms on the baseline and 15.0
  and 16.0 ms with sharing. The p95 pairs were 23.0 and 21.3 ms, and 21.9
  and 21.9 ms. Direct reads also varied across runs. The trial establishes
  fewer evaluations and database loads. It did not establish a repeatable
  latency improvement.
- **Separate joining the poll from confirming the session.** The integration
  smoke once lost its first vote button across a predicted join and a DOM
  replacement. Its setup could also issue a second session request before
  the first had set its cookie. In a separate two-tab test with deliberately
  overlapping first requests, the browser issued two identities. The first
  tab's stream belonged to one actor while later requests used the other's
  cookie. The client serializes first-session requests with an origin-scoped
  Web Lock when available. The test waits for the authoritative join receipt
  before holding a cast request and checks that the snapshot actor matches the
  cookie's actor. Browsers without Web Locks retain ordinary session bootstrap.
- **Use only the checked browser artifact.** Review found a fallback to an
  older release directory if the dedicated browser artifact was absent. The
  server opens only the size-optimized artifact produced and checked by the
  launcher. A missing artifact now causes startup to fail.

The [engine tests](../../../runtime/core/engine/src/prepared_view.rs) and
[store tests](../../../runtime/core/server/src/store/shared_view_tests.rs) cover
the work counts, freshness and actor boundaries. These trials cover one class
of public fixture readers. General label equivalence, paired worlds, and the
reference-machine gates remain open.
