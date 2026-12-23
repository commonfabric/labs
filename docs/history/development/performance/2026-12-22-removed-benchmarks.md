---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "Catalog of the benchmarks removed with the TypeScript runtime, and of the benchmarks that existed two days later."
---

# Benchmarks before and after the switch to the Rust runtime

The switch to the Rust runtime (labs#10529, commit `08fa7a23e2`, 2026-12-20)
removed the TypeScript runtime and the benchmarks that measured it. This record
lists each removed benchmark, how it ran, and what measured the same cost on
2026-12-22, at commit `67060ab37e`. The
[benchmark plan](../../../plans/benchmarks.md) uses it to choose what to build.

## Summary

| | Before the switch | On 2026-12-22 |
| --- | ---: | ---: |
| Benchmark files (`*.bench.ts`) outside `patterns-legacy/` | 128 | 17 |
| Files in the scheduled CI report | 108 | 4 |
| Timings in the scheduled CI report | 1,110 | 28 |
| Of those, timings of product code | 1,098 | 16 |
| Timings of a whole page or app in that report | 35 | 0 |

- 111 files were removed. 102 of them ran in CI and gave 933 timings.
- Nothing on 2026-12-22 fully replaces any of the 111 on a schedule.
- 24 are partly replaced. Most of the replacements run only when someone or an
  agent starts them.
- 30 have no replacement, although the new system does comparable work.
- 57 have no counterpart. They timed parts that the new runtime does not have.

## How the removed benchmarks ran

`.github/workflows/benchmarks.yml` ran `deno bench` over the listed files every
four hours on a 32-core GitHub-hosted machine. A run took 60 to 100 minutes. It
built and started the old server, because nine of the files drove an app from
end to end.

GitHub kept each report (the `bench-results` artifact) for 90 days. The team
dashboard charted every timing on its `/bench` page over 45 days. It divided
each run by a measurement of the machine's speed, taken in the same run. Two
tiles summarized the trend. Five page timings made up the "key benchmarks" tile.

No timing could fail a check. People and agents watched the charts, and the
charts found real slowdowns: labs#9779 repaired three, labs#9780 one, and
labs#10180 one.

The last report made before the switch is in
[run 50648324316](https://github.com/commonfabric/labs/actions/runs/50648324316).
GitHub deletes it in March 2027.

## Removed benchmark files

"Cases in CI" is the number of timings the file gave in that last report. "No
counterpart" means that the new runtime has no such part. `gate-a`,
`bench-row-demos`, `load.py` and `mail-store` are described under
[What exists now](#what-exists-now).

### Whole pages and several people at once

These timed what a person waits for. They are the most useful of the removed set.

| File | What it measured | Cases in CI | Replacement | Where |
| --- | --- | ---: | --- | --- |
| `patterns/integration/topic-board-navigation` | Sign in to a Topics board, open a Topic, follow a reference, comment, follow a backlink, in a browser | 8 | Partly | `bench-row-demos` times the same actions; run by hand |
| `patterns/integration/topic-board-scale` | Open and reopen a Topics board of 100 Topics (300 and 1,000 on request) | 2 | Partly | `bench-row-demos` at 100, 1,000 and 10,000; run by hand |
| `patterns/integration/fabrichat-room` | Sign in to a twelve-member chat room, show its messages, send, react, open a thread | 7 | Partly | `bench-row-demos`; run by hand |
| `patterns/integration/fabrichat-room-scale` | Open and send in a chat room of 10 and 30 messages | 4 | Partly | `bench-row-demos` at 10 to 10,000 messages; run by hand |
| `patterns/integration/fabrichat-send-burst` | Four people send two messages each at once, until all clients agree | 1 | Partly | `bench-row-demos` times each receipt and the settled result; run by hand |
| `patterns/integration/fabrichat-setup` | Create a person's Home, profile and first room; reopen the Home | 5 | Partly | `gate-a home` creates a Home on the server, by hand; no page timing of a first visit |
| `patterns/integration/lunch-poll-vote-burst` | Ten people cast ten votes each at once, until all ten clients show the result | 1 | Partly | `bench-row-demos`; run by hand |
| `patterns/integration/lunch-poll-read-scale` | Show one changed vote in a poll of 74, 296 and 1,184 votes | 3 | Partly | `bench-row-demos` at the same sizes; run by hand |
| `patterns/integration/piece-grid-stopped` | Load a page showing 13 and 60 app tiles, and its first click | 4 | None |  |
| `runtime/runner/test/default-app-note-create` | Create and remove a note in the default app, without a browser | 3 | None |  |

### Storage and subscriptions

The new server keeps rows in SQLite and sends each client the rows its view selects. The questions remain, but the measured code is gone.

| File | What it measured | Cases in CI | Replacement | Where |
| --- | --- | ---: | --- | --- |
| `runtime/memory/test/v2-engine-read` | Read 256 documents at the newest version and on a fork | 2 | Partly | CI Topics workload: window and detail reads |
| `runtime/memory/test/v2-cached-patch-replay` | Commit repeatedly to a wide document | 2 | Partly | CI Topics workload: durable edit |
| `runtime/memory/test/v2-entity-id-list` | List the identifiers in a space of up to 100,000 documents | 7 | Partly | `mail-store` window reads at up to 1,000,000 rows; run by hand |
| `runtime/memory/test/v2-operation` | Apply and replay text edits on a 100 KB text | not run | None |  |
| `runtime/memory/test/v2-path` | Encode a path and look it up | 5 | No counterpart |  |
| `runtime/memory/test/v2-query-churn` | Add and remove watched queries | 2 | None |  |
| `runtime/memory/test/v2-query-coverage` | Build, extend and refresh a watched graph of documents | 6 | Partly | CI Topics workload: catch up after 50 changes |
| `runtime/memory/test/v2-refresh-schema-closure` | Refresh a session that already holds up to 1,000 schemas | 3 | No counterpart |  |
| `runtime/memory/test/v2-refresh-shared-record` | Drop one of up to 10,000 references to a shared record | 6 | None |  |
| `runtime/memory/test/v2-watch-view` | Apply inserts and removals to a client's copy of a view | not run | None |  |
| `runtime/runner/test/storage` | 55 cases of raw reads and writes in a transaction | 55 | Partly | CI Topics workload: edit, create and batch of 100 |
| `runtime/runner/test/storage-transaction-path` | Read a root and write sibling fields | 3 | No counterpart |  |
| `runtime/runner/test/storage-reactivity-log` | Turn a transaction into a list of what changed | 2 | No counterpart |  |
| `runtime/runner/test/storage-subscription-filter` | Filter subscriptions by what a commit touched | 3 | None |  |
| `runtime/runner/test/storage-subscription-refresh` | Set up and refresh 256 subscriptions on one document | 4 | None |  |
| `runtime/runner/test/storage-mixed-query-refresh` | Refresh queries whose source stays or moves | 2 | None |  |
| `runtime/runner/test/storage-sigil-topology-refresh` | Refresh when links between documents change | 1 | None |  |
| `runtime/runner/test/storage-source-topology-refresh` | Refresh when a document's source changes | 2 | None |  |
| `runtime/runner/test/compact-real` | Whether merging overlapping writes before a commit pays | 6 | No counterpart |  |
| `runtime/runner/test/document-codec-round-trip` | Encode and decode one committed document | 2 | No counterpart |  |
| `runtime/runner/test/selector-tracker` | Find an existing subscription that covers a new one | 4 | None |  |

### Information-flow checks (CFC)

The checks that decide who may see or write a value. They still run on every commit, in Rust.

| File | What it measured | Cases in CI | Replacement | Where |
| --- | --- | ---: | --- | --- |
| `runtime/runner/test/cfc-prepare-ladder` | Check a commit at growing numbers of reads, writes and labels | 81 | Partly | `gate-a server` checks one size, 800 reads and 200 writes; run by hand |
| `runtime/runner/test/cfc-prepare-exact-ladder` | The same with exact counts of reads and writes | 81 | Partly | `gate-a server`, one size; run by hand |
| `runtime/runner/test/cfc-flow-join` | Combine the labels of what a commit read | 9 | Partly | `gate-a server`, inside its one check; run by hand |
| `runtime/runner/test/cfc-label-join` | Combine the labels stored under one document | 3 | None |  |
| `runtime/runner/test/cfc-gate-read-labels` | Check a write to a place with no protection | 2 | None |  |
| `runtime/runner/test/cfc-verifier-metadata` | Check a commit with more and more protected targets | 3 | None |  |
| `runtime/runner/test/cfc-input-witness` | Combine integrity evidence for a document of many derived entries | 3 | None |  |
| `runtime/runner/test/cfc-atom-dedup` | Remove duplicate parts from a growing label | 6 | None |  |
| `runtime/runner/test/cfc-consumed-source-dedup` | Collect the sources a commit read | 10 | None |  |
| `runtime/runner/test/cfc-prepared-digest` | Hash a prepared commit | 36 | No counterpart |  |
| `runtime/runner/test/cfc-canonicalize` | Put labels and watch keys in standard form | 12 | No counterpart |  |
| `runtime/runner/test/cfc-authoritative-cover` | Find the stored label that covers a path | 18 | No counterpart |  |
| `runtime/runner/test/cfc-dereference-coverage` | Decide whether a followed link covers a read | 12 | No counterpart |  |
| `runtime/runner/test/cfc-path-index` | Match paths against wildcard templates | 18 | No counterpart |  |
| `runtime/runner/test/cfc-trailing-cover` | Match paths against trailing wildcards | 4 | No counterpart |  |
| `runtime/runner/test/cfc-schema-at-path` | Find the schema of a nested value | 5 | No counterpart |  |
| `runtime/runner/test/cfc-schema-inherited-defs` | Carry shared schema definitions into a nested schema | 8 | No counterpart |  |
| `runtime/runner/test/cfc-staged-reference` | Check chains of references written in one commit | 12 | No counterpart |  |
| `runtime/runner/test/cfc-envelope-change-notification` | Add one element to a growing labeled list | 2 | No counterpart |  |
| `runtime/runner/test/cfc-label-sync-strategy` | Whether showing a label needs a sync | 6 | No counterpart |  |
| `runtime/runner/test/cfc-label-view` | Copy and merge label views for rendering | 19 | No counterpart |  |
| `runtime/runner/test/snapshot-memo` | Reuse a derived label view in one scope | 12 | No counterpart |  |

### Server-side running of apps

The new server runs compiled handlers and views itself, so the loop these timed is gone.

| File | What it measured | Cases in CI | Replacement | Where |
| --- | --- | ---: | --- | --- |
| `runtime/runner/test/handler-dispatch-cost` | One event from send to commit, by phase, as the handler's list grows | 18 | Partly | `gate-a server`: handler and batch; run by hand |
| `runtime/runner/test/aggregate` | Change one row and settle the totals over it | 36 | Partly | `gate-a` Lunch Poll cast; run by hand |
| `runtime/runner/test/executor-park-reactivation` | Bring an idle space back into service | 4 | Partly | CI Topics workload: wake from disk; `gate-a many` for 5 to 100 spaces, by hand |
| `runtime/runner/test/executor-sustained-input` | Time until an input is served while more keep arriving | 1 | Partly | `load.py`, whole server under load; run by hand |
| `runtime/runner/test/demand-pass` | Read what clients currently watch | 6 | None |  |
| `runtime/runner/test/demanders-of-roots` | Find who watches a set of values | 2 | None |  |
| `runtime/runner/test/view-replication` | Select the values a client's view needs | 9 | None |  |
| `runtime/runner/test/view-producer-proof` | Prove a client's values are current | 4 | Partly | CI Topics workload: unchanged parked view |

### Scheduler of the old runtime

It decided which computations to rerun. Compiled plans fix that in advance.

| File | What it measured | Cases in CI | Replacement | Where |
| --- | --- | ---: | --- | --- |
| `runtime/runner/test/scheduler` | 23 cases of chains, wide graphs and subscriptions | 23 | No counterpart |  |
| `runtime/runner/test/scheduler-backoff-clearing` | Clear retry delays at the end of a pass | 1 | No counterpart |  |
| `runtime/runner/test/scheduler-demand-roots` | Mark what is being watched | 4 | No counterpart |  |
| `runtime/runner/test/scheduler-event-preflight` | Prepare an event over a broad graph | 4 | No counterpart |  |
| `runtime/runner/test/scheduler-invalid-causes` | Record why a computation must rerun | 6 | No counterpart |  |
| `runtime/runner/test/scheduler-materializer-fanout` | One write that affects many computations | 3 | No counterpart |  |
| `runtime/runner/test/scheduler-pull-seeds` | Pull many values that share one stale input | 2 | No counterpart |  |
| `runtime/runner/test/scheduler-stale-propagation` | Mark dependents stale in chains, diamonds and fans | 5 | No counterpart |  |
| `runtime/runner/test/push-pull-patterns` | Update one element under `map`, `filter` and `flatMap` | 12 | No counterpart |  |
| `runtime/runner/test/materializer-writers` | Find who writes the values a commit read | 3 | No counterpart |  |
| `runtime/runner/test/pattern-binding` | Bind a pattern's nodes to its data | 4 | No counterpart |  |
| `runtime/runner/test/read-stats` | Cost of counting reads | 2 | No counterpart |  |

### Values and links of the old runtime

A cell was the old runtime's unit of stored, reactive data. The new runtime has rows.

| File | What it measured | Cases in CI | Replacement | Where |
| --- | --- | ---: | --- | --- |
| `runtime/runner/test/cell` | 48 cases of creating, reading and writing cells | 48 | No counterpart |  |
| `runtime/runner/test/cell-set` | Write nested objects and arrays of different sizes | 30 | No counterpart |  |
| `runtime/runner/test/cell-set-shape` | Phases of writing an object | 4 | No counterpart |  |
| `runtime/runner/test/cell-set-array-shape` | Phases of writing an array | 3 | No counterpart |  |
| `runtime/runner/test/cell-set-nested-array-docs` | Write arrays whose elements are separate documents | 2 | No counterpart |  |
| `runtime/runner/test/cell-set-flat-index-list` | Write and read a flat list of many small items | 27 | No counterpart |  |
| `runtime/runner/test/cell-immutable` | Create an unchanging value | 8 | No counterpart |  |
| `runtime/runner/test/immutable-cell-codec` | Address an unchanging value by its content | 18 | No counterpart |  |
| `runtime/runner/test/cell-read-path` | Read by key and by index | 5 | No counterpart |  |
| `runtime/runner/test/cell-schema-read-depth` | Read through deeper schemas | 7 | No counterpart |  |
| `runtime/runner/test/cell-schema-read-width` | Read one field of every row, at once or on demand | 12 | No counterpart |  |
| `runtime/runner/test/cell-value-checks` | Check a value before storing it | 6 | No counterpart |  |
| `runtime/runner/test/convert-cells-to-links` | Replace cells by links before a write | 6 | No counterpart |  |
| `runtime/runner/test/eager-link-read` | Read a list of 200 and 2,000 links | 2 | No counterpart |  |
| `runtime/runner/test/link-scan-dereference` | Walk a list of links | 3 | No counterpart |  |
| `runtime/runner/test/link-resolution` | Follow links and aliases | 9 | No counterpart |  |
| `runtime/runner/test/lazy-view-epoch` | Read a view as of an earlier moment | 6 | No counterpart |  |
| `runtime/runner/test/frozen-reads-cache` | Keep read results across writes | 6 | No counterpart |  |
| `runtime/runner/test/runtime-read-tx-fallback` | Read outside a transaction | 3 | No counterpart |  |
| `runtime/runner/test/host-value-of` | Turn stored values into plain ones for a host | 4 | No counterpart |  |
| `runtime/runner/test/sink-traversal` | Deliver nested values to a listener | 2 | No counterpart |  |
| `runtime/runner/test/traverse-anyof` | Walk values whose type is one of several | 8 | No counterpart |  |
| `runtime/runner/test/traverse-anyof-links` | The same across linked documents | 7 | No counterpart |  |
| `runtime/runner/test/traverse-replay` | Replay recorded walks | 4 | No counterpart |  |
| `runtime/runner/test/wish-mentionable-schema` | Search other spaces for things to mention | 2 | No counterpart |  |

### Loading and starting apps

| File | What it measured | Cases in CI | Replacement | Where |
| --- | --- | ---: | --- | --- |
| `runtime/runner/test/esm-loader` | Compile and start a pattern of several files | 1 | None | Compiling, installing and first start are not timed |
| `runtime/runner/test/esm-verifier` | Verify a pattern's compiled modules | 12 | Partly | `gate-a mixed`: verify an unseen plan; run by hand |
| `runtime/runner/test/ses-boundary` | Cost of the sandbox around pattern code | 3 | No counterpart |  |
| `runtime/runner/test/supplied-source-open` | Open a built-in surface again | 1 | None |  |
| `runtime/piece/test/piece-cold-runtime` | Open and add an app in a new process | 2 | Partly | `bench-row-demos`: first open after a server start; run by hand |
| `runtime/piece/test/piece-ops` | Start and fetch an existing app | not run | Partly | `bench-row-demos`; run by hand |
| `runtime/piece/test/piece-registration` | Add one and four apps to a space | not run | None |  |

### Browser and file system

The new client also runs in a browser worker, and the file-system mount still exists.

| File | What it measured | Cases in CI | Replacement | Where |
| --- | --- | ---: | --- | --- |
| `runtime/html/bench/dom-event-crossing` | One page event from the page to the worker | not run | None |  |
| `runtime/html/bench/worker-reconciler-mount` | Show and remove a list of components | not run | None |  |
| `runtime/runtime-client/bench/ipc-crossing` | One whole message between worker and page | not run | None |  |
| `runtime/runtime-client/bench/ipc-crossing-steps` | The same, one step at a time | not run | None |  |
| `runtime/fuse/entity-projection` | List and refresh up to thousands of entries as files | 16 | None |  |
| `runtime/state-inspector/test/reconstruct-range` | Rebuild an old state from history | not run | None |  |
## Other measurements removed

| Measurement | What it did | Replacement |
| --- | --- | --- |
| Topics browser measurement (`patterns/integration/topics-browser-measurement.ts`) | Counted the reads behind one action on a Topics page | None |
| Read limits of the Lunch Poll view | Failed a pull request when showing 74, 296 or 1,184 votes read more than a fixed number of values | None for an app. Tests of the Rust store limit rows read for single store operations. |
| Read limit of a Topics row (`patterns/apps/topics/collection-budget.test.tsx`) | Failed a pull request when one row needed more documents as the board grew | None |
| Index maintenance probe (`scripts/collection-index-cost.ts`) | Counted the work of keeping an index up to date | None |
| Labeled mapped render (`runtime/cli/test/fixtures/cfc-flow-labels/`) | Timed information-flow checks over 11, 50 and 150 rows | None |

## Removed before the switch

Four files went with the code they measured: two for the old module loader
(`fc5f6204df`, 2026-06-10) and two for the scheduler's saved state (`71e99fc337`,
2026-08-21). None needs a replacement.

## What exists now

### On a schedule

Both jobs of `benchmarks.yml` run every four hours.

| Job | What it measures | Where results go |
| --- | --- | --- |
| Run Benchmarks | Cache lookups, text keys and comparison of arrays, plus the machine's own speed | `bench-results`, charted on the dashboard |
| Measure compiled row Topics workloads | 52 timings of a Topics board of up to 10,000 Topics inside the Rust engine, with the rows, pages and bytes read. It uses a plan written by hand, not the shipped app. | `compiled-row-bench-results`, which nothing reads |

The second job takes about ten minutes. Eight of them build the program, because
the job keeps no build cache.

### Run by hand

| Tool | What it measures |
| --- | --- |
| `deno task bench-row-demos` | Home, chat, poll, shared note and Topics in Chrome and over the socket: first open, reload, each main action as seen by the author and by a second person, bursts, and growth with size. It uses a demonstration client. |
| `runtime/client/scripts/bench-shipped.ts` | The published page and the installed Topics and FabriChat apps, on the Watershed machine |
| `gate-a` (`runtime/core/workloads/document_control/`) | Single operations of the engine: one event, a batch of 100, a join, an information-flow check, a rule across spaces, reading 5 to 100 spaces, Home, chat and mixed lists |
| `runtime/core/workloads/load.py` | One server under steady load from many signed-in users |
| `mail-store` (`runtime/core/workloads/mail/`) | A store of up to 1,000,000 messages |
| `commonfabric-core-floors` and `harness-kit floors` | The least time the same work can take when written by hand; the agent harness |
| The other 13 of the 16 `*.bench.ts` files under `base/` (three run on the schedule above) | Encoding, hashing, bytes and collections |

### Limits that fail a pull request

- The browser's WebAssembly module and JavaScript have size limits.
- Tests of the Rust store limit the rows read by single operations.
- `runtime/core/server/tests/indexed_views.rs` checks that views of the shipped
  Topics app find their rows through an index and read no others.
- No check limits the work of a whole action in a shipped app, such as opening a
  page or sending a message. No check limits its time.
- The old read limits for Lunch Poll and Topics survive only as files in
  `patterns-legacy/`, which CI does not run.

## How steady the timings are

The CI job for Topics workloads ran twelve times on `main` between 2026-12-20 and
2026-12-22, at twelve commits. The table compares the 52 timings.

| Quantity | Difference between the lowest and highest of twelve runs |
| --- | --- |
| Time of one operation, middle value of the 52 | 79% |
| Rows read, rows decoded, database steps, syncs | 0% for all 52 |
| Pages and bytes read | 0% for 33, at most 10.3% for the others |

The runs were at twelve different commits, so a part of the time difference can
come from the code. A trial on the same day measured one build only
([run 51150567865](https://github.com/commonfabric/labs/actions/runs/51150567865)).
Two GitHub-hosted machines with different processors each built the program
once, copied it, and ran the two copies in turns, three times each.

| Difference between two copies of one build, middle of three runs | Machine 1 | Machine 2 |
| --- | ---: | ---: |
| Middle value of the 52 timings | 0.5% | 0.4% |
| Nine of ten timings are within | 1.3% | 0.8% |
| Largest, for timings above one microsecond | 6% | 1% |
| Largest, for the three timings near one microsecond | 20% | 14% |

The same trial counted the processor instructions of four short `gate-a`
workloads with Valgrind, three times on each of two machines. The six totals of
each workload were within 0.5%, although one machine had an AMD and the other an
Intel processor. The totals include the preparation of the test data. One count
took between one and five minutes.
