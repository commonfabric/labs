# M2 Store and commit

Milestone 2 of [the implementation plan](README.md). It builds the part of
the core that keeps rows: the SQLite layout, event admission, the sequencer
and its batches, the memory image, durability, parking, and recovery.

Specification:
[Store and commit](../../specs/compiled-row-runtime/06-store-and-commit.md).

Needs: [M1](m1-core-foundations.md).

## Why restart is tested from the first commit

A store can behave correctly for as long as its process lives and still
lose or overwrite data across a restart: a counter that starts again at
zero, a label whose meaning was only in memory, a checkpoint that was
sufficient when written and is not after later writes. Every test in this
milestone that checks a property of a running store checks it again after
the database is closed and reopened.

## Work packages

M2.1 comes first. M2.2 to M2.5 own different modules of the `store` crate
and run at the same time. M2.6 and M2.7 need M2.3. M2.8 needs all of them.

### M2.1 The schema and the binding

- [ ] **Goal.** The `store` crate opens a space's database, creates the
      tables and indexes a plan's relations need, and reads and writes rows
      through one binding that counts rows read, pages read, and syncs.
- **Read first.** Store and commit: the schema, durability.
- **Files owned.** `runtime/core/store/src/schema/` and
  `runtime/core/store/src/binding/`.
- **Rules.** The fields a plan selects, orders, or joins on are table
  columns, and so are the label identifiers. Each index is led by the label
  class. Each reference column has an inverse index. A sync reaches stable
  media: on macOS the binding sets `fullfsync`. The write-ahead log is
  checkpointed so that it stays bounded.
- **Tests.** A window read uses the index and reads a number of rows
  proportional to the rows returned, at three sizes. The write-ahead log
  stays under a stated bound across 100,000 commits.

### M2.2 Events

- [ ] **Goal.** Admission assigns each event a durable ingress identifier
      before it runs, records a retry key scoped to its principal and
      target, and records its outcome.
- **Read first.** Store and commit: events.
  [Data model](../../specs/compiled-row-runtime/05-data-model.md): DATA-18.
- **Files owned.** `runtime/core/store/src/events/`.
- **Tests.** T-DATA-2. A retry key sent by another principal, or to another
  target, is a new action. An ingress identifier is never reused after a
  restart, with the process killed at each point of admission.

### M2.3 The sequencer and the batch

- [ ] **Goal.** The sequencer takes every queued event as one batch, runs
      each handler against the state its predecessors left, reaches each
      verdict before anything is written, and writes the batch's log record
      and its changed rows in one transaction with one sync.
- **Read first.** Store and commit: the sequencer, the batch log.
- **Files owned.** `runtime/core/store/src/sequencer/` and
  `runtime/core/store/src/log/`.
- **Rules.** Each event keeps its own outcome. A refused event writes
  nothing but its outcome. The log record holds the prior value of each row
  changed, and there is no second table of superseded rows.
- **Tests.** A batch gives the same rows, labels, refusals, and outcomes as
  the same events committed one at a time. Rows written per event equal the
  handler's own writes plus the batch's one log record. One hundred queued
  events perform one sync.

### M2.4 The memory image

- [ ] **Goal.** A relation's rows are loaded as one array per column, in
      chunks. A commit builds a new root that shares unchanged chunks. A
      reader on any thread holds a root and reads it without a lock.
- **Read first.** Store and commit: the memory image, positions.
- **Files owned.** `runtime/core/store/src/image/`.
- **Rules.** A space has a sequenced position and a durable position. Reads
  use the durable one. A relation is loaded the first time a handler or a
  join needs it, and a relation nobody reads is dropped.
- **Tests.** Readers on other threads see a consistent root at a stated
  position while the sequencer commits. The sequencer's commit time does
  not change with the number of readers. Bytes retained after a relation is
  dropped return to the level before it was loaded.

### M2.5 The dictionary and the policies

- [ ] **Goal.** Label identifiers, their atoms and clauses, and policies
      are stored in the space's database and loaded on open.
- **Read first.**
  [Labels and policy](../../specs/compiled-row-runtime/08-labels-and-policy.md):
  LABEL-1 to LABEL-8.
- **Files owned.** `runtime/core/store/src/labels/`, with the kernel's
  in-memory form from M1.7.
- **Tests.** T-LABEL-3. No identifier has a placeholder meaning after a
  reopen.

### M2.6 Parking and waking

- [ ] **Goal.** A space parks by closing its file and holding nothing in
      memory, and wakes by reading its head position and the pages a request
      needs.
- **Read first.** Store and commit: parking and waking.
- **Files owned.** `runtime/core/store/src/park/`.
- **Tests.** After a park the process holds no memory for the space, by
  measurement and not by a counter the store reports. A wake reads a number
  of pages that is the same at three history sizes.

### M2.7 Recovery

- [ ] **Goal.** The store reopens to a consistent state after a crash at any
      step of admission, of a batch, of a park, and of a checkpoint.
- **Read first.** Store and commit: recovery.
- **Files owned.** `runtime/core/store/tests/crash/` and the fault points.
- **Tests.** For each fault point: the process is killed there, the
  database is reopened, every acknowledged event is present, no
  unacknowledged event is half applied, and the next event gets a fresh
  ingress identifier.

### M2.8 The store's figures

- [ ] **Goal.** The results script reports "one event", "the same, through
      the durable commit", "a burst of 100", and "wake a space parked on
      disk", with a trivial handler, beside their floors.
- **Role.** One implementer adds the benchmarks. The measurer runs them on
  the reference machine.

## Gate

- Every test passes after a close and reopen as well as in a running
  process.
- Every crash point recovers.
- The counts hold: one transaction and one sync per batch, and rows written
  per event equal the handler's writes plus one log record, with index and
  change-index entries counted apart.
- The durable event and the wake are within five times their floors, or the
  cause is recorded.
