# Compiled row runtime server controls

This inventory follows the
[server and search targets](../../../../docs/specs/compiled-row-runtime/01-targets-and-measurement.md#server-targets).
A control uses the current runtime and matches the target's endpoint,
authorization, and sync conditions. Where the table identifies an existing path
with work pending, keep that row open in M0.3.

## Runnable two-hop server walk

Run from the repository root with an existing scratch directory on a file-backed
volume.

```sh
CF_LOG_LEVEL=error deno run --frozen -A runtime/memory/bench/compiled-row-controls/two-hop.ts /path/to/scratch 1
```

The last argument sets the number of samples per scale. The command writes one
JSON line per scale, containing raw samples, independently counted seeded
revisions, the observed response size, and the measured endpoint. Each row marks
validation partial and names the conditions outside the measurement. The M0
results script owns aggregations and the record of figures. The local smoke
command runs one sample per scale.

The workload seeds a root, 1,000 parent documents, and 1,000 leaves through
memory v2's session transaction path. There are 100, 1,000, or 10,000 extra
revisions, split between earlier values of selected leaves and unreachable
leaves of the same shape. The selected values and returned membership are fixed
across scales. The fixture checks the revision count directly in SQLite. Each
sample starts a fresh server in the benchmark process, opens a read-only session
under the enforced space access-control list, and calls `Server.graphQuery`
directly. Opening the session loads its engine before timing. The benchmark
measures the first graph evaluation, from the server request through assembly of
the in-process response. It checks the root, parent links, and all leaf values
after timing.

The fixture uses the stock in-process session authorizer and public documents.
The query path enforces space access. It uses recipient-blind traversal and
returns document snapshots. Its per-recipient CFC clearance and label-filtered
projection, where required, would run in a separate boundary outside this call.
Compare this figure only to the equivalent two-hop walk on public data with the
same response and authorization costs. There are no pattern handlers, browser,
remote transport, or pattern seed events in this fixture.

Network round trips are zero by construction because the timed call enters the
server directly. The returned snapshot count counts the response, not reads or
work inside the store. The binding used here exposes no per-query SQLite
row-read, page-read, or sync counters. Query traversal statistics count the
runtime's own operations and do not fill those external-counter fields under
TGT-5. Any comparison using the control still needs a matched endpoint and those
missing counters reported as unavailable.

## Runnable CFC commit preparation

```sh
CF_LOG_LEVEL=error deno run --frozen -A runtime/runner/test/cfc-prepare-compiled-row-control.ts /path/to/scratch 1
```

This reuses the
[CFC ladder fixture](../../../runner/test/cfc-prepare-ladder-fixture.ts). It
keeps its source's 800 label entries and constructed transaction fixed while
varying earlier file-backed SQLite revisions. History includes prior versions of
the selected source and off-selection documents. The fixture reads back the
history count from SQLite before installing the fixed labeled source. Each
sample starts a fresh transaction with 800 read activities and 200 write
attempts, checks those input sizes, runs the production
`Runtime.prepareTxForCommit` boundary, and checks for the prepared verdict. The
timing excludes building the journal, asserting the verdict, and aborting the
prepared transaction.

The fixture runs with `enforce-explicit` and persisted flow labels under a
loopback storage manager. The current measurement covers preparation rather than
the eventual store's admission of the commit. It uses fixture labels, has no
production ACL setup, and has no independent computation of the prepared labels.
Its input sizes are observed from the journal outside the timed call and are not
counts of work performed by the CFC check.

## Target inventory

### Within one space

| Target                                                                          | Current runtime operation and control status                                                                                                                                                                                                                                                                                                                                                 |
| ------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| One event through handler, CFC check, and incremental derivation                | The executor's serving wave drains the event and derivations through the [SpaceServer](../../../runner/src/executor/space-server.ts). The wave includes settlement and can process unrelated work. A separate endpoint at one event and its derivation before commit still needs a control.                                                                                                  |
| Same event through the durable commit                                           | The same serving path has a wave commit through [memory v2](../../v2/server.ts) and the [engine](../../v2/engine.ts). A matched event workload, durable-sync qualification, and observation that the accepted wave contains the event and its derivation are pending.                                                                                                                        |
| 100 concurrent events to one pattern, durably settled without conflict rollback | The [vote-burst workload](../../../../patterns/integration/lunch-poll-vote-burst.bench.ts) and [serving waves](../../../runner/src/executor/space-server.ts) provide starting points. A server-only control with 100 independent events, durable receipts for all, and externally checked rollback counts is pending. The vote-burst client's visible result cannot establish that endpoint. |
| Two-hop walk over 2,000 rows with no kept state                                 | [Runnable public graph walk](two-hop.ts), with its exact endpoint and CFC boundary described above.                                                                                                                                                                                                                                                                                          |
| CFC check of a commit with 800 reads and 200 writes                             | [Runnable CFC preparation](../../../runner/test/cfc-prepare-compiled-row-control.ts) with a fixed journal and 100, 1,000, and 10,000 unrelated revisions. Its exact preparation endpoint and validation gaps are described above.                                                                                                                                                            |

### Reads on demand

| Target                                                                          | Current runtime operation and control status                                                                                                                                                                                                                                                                                              |
| ------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 50-row window of a maintained view                                              | [Watch benchmarking](../../test/v2-watch-view.bench.ts) exercises maintained document demand and delivery. The server cache does not expose an ordered maintained relational window with stable row membership and clearance-filtered projection. No exact server counterpart.                                                            |
| Board summary of about 200 rows from a maintained view                          | The [executor](../../../runner/src/executor/space-server.ts) maintains pattern outputs, and the [graph server](../../v2/server.ts) reads projected shapes from cells. A control needs a real board pattern whose kept summary has the same content, 200-row scope, and authorization. The graph read alone does not compute that summary. |
| Read a parked view that has not changed                                         | [Parked runtime retention](../../../runner/src/executor/parked-runtime.ts) keeps whole runtime state. There is no independently addressable parked relational view that retains a result and its own completion position. No exact counterpart.                                                                                           |
| Catch a parked view up with 50 relevant changes among 10,000 irrelevant commits | [Graph coverage benchmarking](../../test/v2-query-coverage.bench.ts) contains differential refresh for a tracked graph. It holds live tracked state and receives explicit dirties. It has no retained parked-view position from which it finds relevant history. No exact counterpart.                                                    |
| Cold view over 1,000 in-memory rows with no durable write or retained heap      | [Graph query evaluation](../../v2/query.ts) can walk an untracked graph and a historical query can bypass the evaluation cache. A cold relational computation on 1,000 resident rows with recipient-specific clearance and the specified audit behavior has no corresponding endpoint.                                                    |
| Wake a space parked on disk and return a read or fire a rule                    | [SpaceServer](../../../runner/src/executor/space-server.ts) has production parking and a new activation. A control needs the current host back to a state with all space-owned state and files released, then starts timing at request ingress. The two-hop fixture opens the session before timing and is not this control.              |

### Across spaces on one server

| Target                                                                   | Current runtime operation and control status                                                                                                                                                                                                                                                                                   |
| ------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Join or follow a statement across two spaces                             | The memory graph records [crossings](../../test/v2-sync-crossings.test.ts) and the [runner resolves a cross-space value](../../../runner/test/cross-space-value-read.test.ts). A one-server control through the real host needs both grants and a result at the resolved statement rather than merely a crossing notification. |
| Commit in one space fires a rule in another through both durable commits | [Executor cross-space tests](../../../runner/test/executor-cross-space.test.ts) drive the real path. A control must verify both durable commits, correlate the cause to the rule's response, and match the selected reference sync. Timing the source acknowledgement misses the destination commit.                           |
| Read summary and labels from 100 spaces in parallel                      | Per-space queries and [SQLite read labeling](../../v2/sqlite/row-label.ts) supply building blocks. A single current-runtime server operation for the compiled fan-out of 100 label-checked summaries is absent. A driver that creates a new fan-out engine would not be a control.                                             |
| Same summary with all 100 spaces parked on SSD                           | Same fan-out gap. A cold-open loop also misses simultaneous wake, per-space authorization, and a joined observable summary.                                                                                                                                                                                                    |

### Across servers

| Target                                                     | Current runtime operation and control status                                                                                                                                                                                                                                                     |
| ---------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Read a leased mirror of a remote projection                | [View replication](../../../runner/src/view-replication-client.ts) consumes view delivery. Its delivered views do not expose the target's server-to-server projection mirror with a lease gating local reads. Execution ownership leases protect a different resource.                           |
| Remote write through the local view or rule and its commit | [Routed memory](../../v2/routed-host.ts) moves storage messages and [the executor](../../../runner/test/executor-cross-space.test.ts) applies local cascades. A lease-governed remote projection push with a receiver-side commit through the specified path has no exact counterpart.           |
| Several hops to 1–20 remote spaces with one parallel stage | [Routed sessions](../../v2/routed-host.ts) support per-space routing. The runtime has no one-stage, authorization-matched fan-out across graph hops producing the target's result.                                                                                                               |
| Same read with the remote spaces parked on disk            | Same remote-stage gap, with the additional requirement that every remote engine and its store begin closed. A cold routed session alone does not cover the stage.                                                                                                                                |
| Commit depends on current remote state                     | [Current memory currency tests](../../test/v2-server-currency-across-spaces.test.ts) check a commit against its cross-space basis. They do not establish the target's server-to-server confirmation fence, grant-revocation ordering, and subsequent local durable commit. No exact counterpart. |

### Search

The specification explicitly records no current server search counterpart. This
applies to one-shot text search, maintained text search after an edit, in-memory
nearest search, indexed nearest search, and the durable event that updates both
a searched field and its vector. SQLite full-text or vector queries written for
M0.7 are floors.
