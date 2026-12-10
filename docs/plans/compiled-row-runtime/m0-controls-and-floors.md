# M0 Controls, floors, and the reference machine

Milestone 0 of [the implementation plan](README.md). It builds no engine. It
records what today's runtime does under the target conditions, what each
operation costs when written by hand, and on what hardware the durable
targets are judged. Every later figure is printed beside these.

Specification:
[Targets and measurement](../../specs/compiled-row-runtime/01-targets-and-measurement.md).

## Why this comes first

A target that is already missed by a hand-written loop needs a different
design, and it is cheaper to learn that before the engine exists. A
comparison against today's runtime is only meaningful when both sides end at
the same point and run under the same conditions, and today's benchmarks do
not all end where the targets end.

## Work packages

Packages 0.1 to 0.4 and 0.6 own different files and run at the same time.
0.5 needs 0.1 and 0.2. 0.7 needs 0.6. 0.8 needs all of them.

### M0.1 The harness runs under the target conditions

- [ ] **Goal.** [The multi-runtime harness](../../../patterns/integration/multi-runtime-harness.ts)
      can run a scenario with an injected 50 ms round trip on the socket
      between each client and the server, the space's access-control list
      enforced, a file-backed store, and a parked start.
- **Read first.** Targets and measurement: "End-to-end targets" and its
  conditions, TGT-3, TGT-4, TGT-15.
- **Files owned.** The harness, and a new delay proxy beside it.
- **Tests.** T-TGT-4: an empty round trip through the proxy takes 50 ms
  within a stated tolerance. A scenario that starts parked shows no open
  database file for the space before the first request.
- **Out of scope.** Changing what today's runtime does.
- **Done when.** One existing integration scenario passes with all four
  conditions on.

### M0.2 Each control ends where its target ends

- [ ] **Goal.** For each end-to-end target there is a scenario on today's
      runtime that starts at the gesture or navigation and ends when the
      stated viewers' screens show the result.
      [The vote-burst benchmark](../../../patterns/integration/lunch-poll-vote-burst.bench.ts)
      runs at ten voters and ten options with server execution on, and ends
      when the last browser shows the correct winner.
- **Read first.** TGT-2, TGT-17, the "Workloads" table.
- **Files owned.** The benchmark files under `patterns/integration/` for
  Lunch Poll, FabriChat, Home, and Topics.
- **Tests.** Each scenario asserts the displayed result, and fails if the
  display is wrong when its timer stops.
- **Out of scope.** Fixing the product. A scenario that cannot run under the
  conditions is reported with its failure.
- **Done when.** One scenario per row of the end-to-end table runs to its
  endpoint under M0.1's conditions.

### M0.3 Server controls

- [ ] **Goal.** For each row of the server tables, the counterpart operation
      on today's runtime is benchmarked in one process with no client, or
      the row is listed as having no counterpart with the reason.
- **Read first.** "Server targets", TGT-5, TGT-16.
- **Files owned.** A new benchmark directory for server controls.
- **Tests.** Each benchmark reports latency and the counts today's runtime
  can report, at 100, 1,000, and 10,000 rows of unrelated history.
- **Done when.** Every row has a benchmark or a recorded reason.

### M0.4 The Rust workspace and its checks

- [ ] **Goal.** `runtime/core/` is a Cargo workspace with a pinned toolchain
      and one empty crate. Continuous integration builds it natively and as
      WebAssembly and runs `cargo fmt --check`, `cargo clippy` with warnings
      as errors, and `cargo test`.
- **Read first.**
  [Core execution](../../specs/compiled-row-runtime/04-core-execution.md),
  the sections on the source tree and the two builds.
  `docs/development/DEPENDENCIES.md` and
  `docs/development/automated-gates.md`.
- **Files owned.** `runtime/core/`, and the continuous-integration workflow
  entries for it.
- **Tests.** A deliberately misformatted file and a clippy warning each fail
  the workflow.
- **Out of scope.** Any engine code.
- **Done when.** A pull request that touches only `runtime/core/` runs the
  Rust checks and no more of the existing lanes than its change requires.

### M0.5 Controls recorded

- [ ] **Goal.** A record under `docs/history/development/performance/` holds
      today's runtime's figure for every end-to-end target and every server
      operation with a counterpart, at one commit, with median, 95th
      percentile, and sample counts.
- **Read first.** TGT-1, TGT-6, TGT-8, TGT-11, TGT-12.
- **Role.** Measurer.
- **Done when.** The record exists, is listed in `docs/history/INDEX.md`,
  and says for each figure what it exercises and what it leaves out.

### M0.6 The reference machine

- [ ] **Goal.** One server machine is named. Its sync call is identified,
      and a test confirms that the call reaches stable media.
- **Read first.** "Reference hardware", TGT-10, T-TGT-5.
- **Files owned.** A document under `docs/development/` that names the
  machine and gives the procedure, and the test.
- **Out of scope.** Choosing the machine. The owner chooses. This package
  proposes candidates with their measured sync times.
- **Done when.** The owner has chosen, and the test passes on that machine.

### M0.7 Floors

- [ ] **Goal.** A crate in the workspace holds, for each read and write
      target, the same operation written by hand with no engine: an indexed
      query in SQLite, a pass over column arrays in memory, and one
      transaction with one sync. Each runs in the native build and, for what
      a browser does, in the WebAssembly build.
- **Read first.** "Floors", TGT-18 to TGT-20, and both "What the budgets
  leave" sections, whose arithmetic the floors test.
- **Files owned.** `runtime/core/floors/`.
- **Floors to write.** A 50-row window of 10,000 rows by an index, in
  SQLite and in memory. A filter and a window as one pass over columns. A
  two-hop walk over 2,000 rows by array index. A check of 1,000 label
  identifiers against a memo table. One transaction that writes one row and
  one log record, with one sync. One transaction that writes 100 rows and
  one log record, with one sync. Opening a database file and reading the
  pages for one indexed lookup. Loading 10,000 rows from SQLite into column
  arrays. Minting 1,000 identifiers. Applying 50 row deltas to a list of
  elements in a browser.
- **Tests.** Each floor asserts its own result against a naive computation.
- **Done when.** Each floor reports a median and a 95th percentile from at
  least 300 samples.

### M0.8 The results script, and the M0 record

- [ ] **Goal.** One script runs every control and every floor at one commit
      and writes one table. The milestone's record is that table with its
      notes.
- **Read first.** TGT-11, TGT-12, T-TGT-1.
- **Files owned.** The results script and its output format.
- **Tests.** T-TGT-1: the script fails if a target row lacks a floor, or
  lacks a control where one exists.
- **Done when.** The record is written and indexed.

## Gate

- Every end-to-end target has a control under the stated conditions, and
  every server target has a control or a recorded reason.
- Every read and write target has a floor.
- The reference machine is chosen and its sync is verified.
- The owner has read the floors against the targets. A target whose floor
  already misses it is changed in the specification, or the design that
  depends on it is changed, before M1 starts.
