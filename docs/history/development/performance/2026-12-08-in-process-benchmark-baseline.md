---
status: historical
created: 2026-12-08
archived: 2026-12-08
reason: "One sequential run of the runner, memory, piece, FabriChat setup, and lunch-poll vote-burst benchmarks on an idle 18-core Apple M5 Max at commit 06aae87ec3, recorded as the baseline cited by the compiled relational runtime plan"
---

# An in-process benchmark baseline, December 2026

## Where this starts

[The compiled relational runtime plan](../../../plans/compiled-relational-runtime.md)
proposes a compiled, relational runtime architecture and names what it expects
to change. This record holds the in-process benchmark figures taken on the day
the plan was written, and how they were collected.

## How it was taken

- Commit `06aae87ec3`, the tip of `main` on 2026-12-08, with no local changes
  to code.
- An Apple M5 Max with 18 cores and 128 GiB of memory, macOS 27.2.1, Deno
  2.9.8. No other benchmark or test suite ran at the same time.
- Each file ran once, one file after another, with `CF_LOG_LEVEL=silent`. A
  figure below is the average per iteration that `deno bench` printed.
- The runner files ran as
  `deno bench --allow-read --allow-write --allow-net --allow-ffi --allow-env --v8-flags=--expose-gc --no-check runtime/runner/test/<name>.bench.ts`.
- The memory files ran as
  `deno bench --no-lock -A runtime/memory/test/<name>.bench.ts`.
- The piece and pattern files ran as `deno bench -A <path>`.

The files were `cell`, `cell-read-path`, `cell-set`, `scheduler`, `storage`,
`handler-dispatch-cost`, `push-pull-patterns`, `pattern-binding`, `esm-loader`,
`ses-boundary`, `cfc-prepare-ladder`, `default-app-note-create`, `demand-pass`,
`link-resolution`, and `storage-transaction-path` under `runtime/runner/test/`;
`v2-engine-read` and `v2-operation` under `runtime/memory/test/`;
`piece-cold-runtime` and `piece-ops` under `runtime/piece/test/`; and the
FabriChat room setup sequence (succeeded in the tree by
`patterns/integration/fabrichat-room.bench.ts` and
`patterns/integration/fabrichat-room-bench-support.ts`) and
`lunch-poll-vote-burst` under `patterns/integration/`.

One run is one sample. The figures are good to the order of magnitude and to
the shape of a series; a difference of 10 or 20% between two of them is not a
finding.

## Storage and transactions

| Benchmark | Average |
| --- | --- |
| Memory engine: read 256 documents at head | 1.3 ms |
| Memory engine: read 256 documents on a fork | 2.1 ms |
| Memory engine: apply a structured operation to a 1,000-node document over a 100-operation suffix | 15.6 ms |
| Storage: `tx.read` only, pre-written, 1,000 reads | 11.9 ms |
| Storage: 100 raw `tx.write` and one commit | 10.5 ms |
| Storage: empty commit | 0.31 ms |
| Storage: commit after 100 writes | 10.1 ms |
| Storage: 100 new entities, writes only | 0.53 ms |
| Storage: 100 new entities, commit only | 6.2 ms |
| Storage transaction path: root read, 100 times | 6.9 ms |
| Storage transaction path: five sibling writes, 100 times | 7.4 ms |

## Cells

| Benchmark | Average |
| --- | --- |
| `Cell.set()` in a single transaction, many sets | 1.8 ms |
| `Cell.set()` in multiple transactions, one set each (100 transactions) | 113.7 ms |
| `Cell.set()` of a small object (5 fields) | 15.1 ms |
| `Cell.set()` of a huge object (200 fields) | 113.8 ms |
| `Cell.set()` of an array of 10 items | 140.0 ms |
| `Cell.set()` of an array of 100 items | 1.5 s |
| `Cell.set()` changing one array element | 1.4 s |
| Cell get of a simple value with a schema, 100 times | 24.3 ms |
| Cell get of a complex object with a schema, 100 times | 24.8 ms |
| Cell read path: complex schema object get, 100 times | 19.1 ms |
| Cell read path: complex schema with `asCell` dereference, 100 times | 30.6 ms |
| Cell sink: subscription execution, 100 value changes | 159.1 ms |
| Cell sink: subscription execution with a schema, 100 value changes | 224.5 ms |
| Cell large: array with 1,000 items, 100 gets | 255.6 ms |
| Cell complex: 10 top-level pieces with 20 linked each, 100 gets | 573.8 ms |

## Scheduler, links, and loading

| Benchmark | Average |
| --- | --- |
| Scheduler: 100 computations reading shared entities | 29.1 ms |
| Scheduler: one source with 100 readers | 23.7 ms |
| Scheduler: chain 50 levels deep | 13.4 ms |
| Scheduler: create 100 cells | 25.3 ms |
| Scheduler: commit after 100 sets | 21.7 ms |
| Demand pass: 1,000, 5,000, and 20,000 instances, unchanged | 0.21, 0.23, and 0.24 µs |
| Demand pass: 1,000, 5,000, and 20,000 instances, one watch added | 0.29, 1.6, and 9.7 ms |
| Link resolution: direct reference | 0.53 ms |
| Link resolution: 6 hops through 3 cells | 1.3 ms |
| Link resolution: reactive list, one element read | 9.9 ms |
| Link resolution: reactive list, whole array read per element | 14.2 ms |
| Pattern binding: 10, 30, 100, and 300 aliases | 0.05, 0.11, 0.32, and 0.88 ms |
| Module loader: compile and evaluate one pattern's modules | 117.6 ms |
| SES: repeated record-graph evaluations | 13.5 ms |
| SES: callback invocation with the shared creator cache | 0.23 ms |
| Piece: get the default pattern and run it in a fresh runtime | 6.7 ms |
| Piece: add one persisted piece in a fresh runtime | 19.8 ms |
| Piece: start an existing piece | 1.3 ms |

## Patterns in the runner

| Benchmark | Average |
| --- | --- |
| Note create and remove, with 0, 32, and 128 notes listed | 14.2, 27.7, and 66.9 ms |
| Handler that walks 74, 296, and 1,184 rows | 15.0, 40.7, and 111.2 ms |
| Handler that reads one scalar by `get` at 74, 296, and 1,184 rows | 13.8, 27.8, and 78.3 ms |
| Handler that reads one scalar by key at 74, 296, and 1,184 rows | 10.8, 6.6, and 5.8 ms |
| Handler that mutates at 74, 296, and 1,184 rows | 10.3, 14.9, and 25.3 ms |
| `mapWithPattern`: one element updated, then pulled | 154.6 ms |
| `filterWithPattern`: membership flipped, then pulled | 332.9 ms |
| `flatMapWithPattern`: expansion flipped, then pulled | 253.4 ms |
| Fan-out of 48 with 24 sinks and 4 pulls | 474.6 ms |

## Preparing a commit's CFC labels

`R` is the number of read paths, `P` the number of written paths, and `E` the
number of entities in the benchmark's store.

| Case | Prepare | Flow | Digest |
| --- | --- | --- | --- |
| R=50, P=8, E=300 | 1.1 ms | 0.32 ms | 0.55 ms |
| R=800, P=8, E=1000 | 3.5 ms | 2.0 ms | 2.4 ms |
| R=50, P=50, E=100 | 5.0 ms | 0.71 ms | 2.1 ms |
| R=800, P=50, E=300 | 7.7 ms | 3.1 ms | 3.9 ms |
| R=50, P=200, E=100 | 15.9 ms | 2.9 ms | 7.3 ms |
| R=800, P=200, E=300 | 23.0 ms | 8.3 ms | 15.3 ms |

Across all 27 cases the prepare time was 1.1 to 3.5 ms at 8 written paths, 5.0
to 7.7 ms at 50, and 15.9 to 23.0 ms at 200.

## FabriChat setup

Each step measures one phase of bringing up a seeded FabriChat space and group
room (`home cold`: cold bring-up of a fresh Home space; `home warm`: re-opening
an initialized Home space; `profile`: creating the member's `#profile`;
`room`: creating and opening a 12-member, 30-message group room; `reopen`:
re-opening that room — the end-to-end journey now split into segments in
`patterns/integration/fabrichat-room.bench.ts` and
`patterns/integration/fabrichat-room-bench-support.ts`). The first column ran
with the environment as it was, in which server execution is on and the serving
loop runs in the benchmark's own process. The second ran with
`EXPERIMENTAL_SERVER_EXECUTION=false`.

| Step | Server execution on | Server execution off |
| --- | --- | --- |
| `home cold` | 16.7 s | 13.6 s |
| `home warm` | 5.7 s | 2.3 s |
| `profile` | 1.2 s | 0.25 s |
| `room` | 4.3 s | 1.7 s |
| `reopen` | 2.1 s | 1.5 s |

## Lunch-poll vote burst

`patterns/integration/lunch-poll-vote-burst.bench.ts` has ten voters each vote
on ten options, with all 100 votes sent before any settles, and measures until
every client holds the whole result.

With the environment as it was, the file exited with status 1 before printing
a measurement. Its output held
`TypeError: Cannot read properties of undefined (reading 'map')` at
`patterns/integration/lunch-poll-vote-burst.bench.ts:158`. The cause was not
investigated.

With `EXPERIMENTAL_SERVER_EXECUTION=false` it ran:

| Measure | Result |
| --- | --- |
| One burst, average | 11.6 s (9.6 to 13.8 s) |
| Rejected commits in one burst, over the 10 sessions | 1,608 |
| Rolled-back writes in one burst, over the 10 sessions | 2,958 |
