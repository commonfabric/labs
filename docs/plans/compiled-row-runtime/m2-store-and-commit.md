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
  columns, and so are the label identifiers. Each index that answers a
  viewer's read is led by the label class: the declared indexes, the
  inverse index of each reference column, and the owner index. The partial
  index on `expiry` is read only by the engine's expiry sweep and has no
  label class (STORE-6). A sync reaches stable media: on macOS the binding
  sets `fullfsync`. The write-ahead log is checkpointed so that it stays
  bounded.
- **Tests.** T-STORE-9: a window of 50 through an index reads a number of
  rows and of pages proportional to 50 at 100, 1,000, and 10,000 rows, and
  decodes no row it does not return, with rows and pages counted at the
  binding and decodes counted at the decoder. T-STORE-8: the write-ahead
  log stays under its stated bound across 100,000 commits while read
  transactions of the length a request takes are open on other
  connections throughout.

The stopped compiled host can move one populated installed public writer
relation from JSON bodies to its checked primitive layout. The operator
supplies the expected current executable digest. The writer fence and a
single SQLite transaction cover validation, backfill, source deletion,
descriptor and index installation. Reopen uses the normal typed path. The
command refuses labeled stores and retains the existing plan, authorities,
keys, revisions and receipts. See [operator use](../../../runtime/core/README.md).

The disposable typed-board rehearsal converted 10,001 rows in 403 ms with
the debug executable on macOS, including open and commit. A five-row priority
window returned identical results and used 64 SQLite VM steps through the
typed index and 43 steps through the existing JSON expression index. The fixture
checks an invalid late row, interruption after source deletion, a second
workload that stays JSON, and retry and authority after restart and restore.
This case does not qualify online conversion, labeled migration, stable-media
timing or the full page/decode counts of T-STORE-9.

The local compiled host checks the main WAL passively at 4 MiB and on
park. At the 8 MiB event-turn watermark, a space waits for its managed
read snapshots before taking a shared writer worker. A separate
connection backfills the WAL in passive mode. The space keeps new
snapshots out through one resumed write so SQLite can reuse the file.
The prior batch's durable results can be delivered while the gate runs.
An unmanaged snapshot can prevent reuse and cause a retryable busy
response. The watermark is checked between turns, so a single admitted
batch can cross it.

Local sustained qualification ran both postures on Apple M5 Max and
APFS. With 2,000 HTTP writes and four cold-view clients on distinct
private scopes, the earlier scheduler peaked at 38.57–61.12 MB across
two trials. The gate peaked at 8.45–8.47 MB and each trial committed
its follow-up write. Writer p95 ranged from 73.03 to 89.20 ms in the
baseline trials and from 79.10 to 79.27 ms with the gate. The integrated
host repeated the HTTP test at 8.45 MB and committed the follow-up.
In the paired native fixture, 10,000 unpaced commits produced a
359.15 MB peak in the baseline posture and 8.43 MB with the gate.

The integrated native host also completed 100,000 unpaced durable
commits with two continuously offered managed readers. The sampled
main WAL peaked at 8,441,912 bytes under the fixture's 16 MiB bound.
All 425 pressured turns resumed. The readers completed 350,374 requests.
Writer acknowledgment p95 was 13.83 ms. The longest read-gate wait
was 293.72 ms. Reference hardware and external connections remain
unqualified by this local fixture.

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
  the same events committed one at a time. T-STORE-2, counted for the
  whole batch: the rows a batch writes to relation tables equal the sum of
  its handlers' own writes, and beside them the batch writes one log record
  in all and one `events` row for each event. Index entries and
  change-index entries are counted apart. One hundred queued events perform
  one transaction and one sync.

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

The native packed-image test counts the requested storage of unique primitive
chunks at 100, 1,000 and 10,000 rows. It checks sharing across two reader roots,
one new chunk after changing a scalar, and weak-reference expiry when the last
root drops. The sizes include fixed arrays and string buffer capacity. They
exclude the persistent trees, `Arc` allocation headers, mixed values and the
allocator's retained pages.

The [managed reader accounting rehearsal](../../../runtime/core/server/tests/store_memory_accounting.py)
compares matched public JSON and typed relations with bounded indexed reads
and a filtered view requiring the full relation. Two subscribed readers
observe the same durable edit. After they disconnect, the OS observes all space file
descriptors closed and the writer lock available. Receipts and expected rows
are checked after wake and process reopen. The rehearsal records external
process RSS. On Darwin, `--darwin-heap` also reads live malloc counts and bytes
without runtime counters. The optional `--sqlite-cli` probe reports pager calls
on the same indexed statement using a separate cold connection. Resident
pages track residency. Live malloc bytes track current allocations. Neither
provides per-space allocation attribution. The full
per-space arena, exact physical wake page counts and post-park zero-byte
assertion still need qualification.

### M2.5 The dictionary and the policies

- [ ] **Goal.** Label identifiers, their atoms and clauses, policies, and
      grants are stored in the space's database and loaded on open.
- **Read first.**
  [Labels and policy](../../specs/compiled-row-runtime/08-labels-and-policy.md):
  LABEL-1 to LABEL-8.
- **Files owned.** `runtime/core/store/src/labels/`, with the kernel's
  in-memory form from M1.7.
- **Tests.** T-LABEL-3. No identifier has a placeholder meaning after a
  reopen. T-STORE-11: a set of flow and clearance decisions that depend on
  the dictionary, on a declared policy, and on a grant and a revocation is
  taken, the database is closed and reopened, and every decision is the
  same. A policy or a grant written in the same transaction as the first
  row that uses it is present after a crash at that transaction's fault
  points, or the row is absent too (STORE-12).

### M2.6 Parking and waking

- [ ] **Goal.** A space parks by closing its file and holding nothing in
      memory, and wakes by reading its head position and the pages a request
      needs.
- **Read first.** Store and commit: parking and waking.
- **Files owned.** `runtime/core/store/src/park/`.
- **Tests.** T-STORE-12. After a park the process holds no memory for the
  space, by measurement and not by a counter the store reports, and no file
  descriptor and no lock. A wake reads a number of pages that is the same
  at three history sizes. A wake that is made to fail at each of its steps
  leaves the space parked, with no lock held, no connection open, and
  nothing in memory, and a retry succeeds (STORE-59).

### M2.7 Recovery

- [ ] **Goal.** The store reopens to a consistent state after a crash at any
      step of admission, of a batch, of a park, and of a checkpoint.
- **Read first.** Store and commit: recovery.
- **Files owned.** `runtime/core/store/tests/crash/` and the fault points.
- **Tests.** T-STORE-13. For each fault point of STORE-61, which include
  each step of a park and a checkpoint: the process is killed there, the
  database is reopened, every acknowledged event is present, no
  unacknowledged event is half applied, and the next event gets a fresh
  ingress identifier. After each reopen the positions in `meta` and
  `partitions` equal those of the last record in `batch_log` (STORE-63),
  and the space is either fully open or parked. The write-ahead log is cut
  at every byte offset of its last frame, and every earlier commit is
  readable. A complete frame that is corrupted is reported as an error and
  is not skipped (STORE-62).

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
- The counts hold for a batch as a whole: one transaction and one sync, rows
  written to relation tables equal to the sum of the handlers' writes, one
  log record for the batch, and one `events` row for each event, with index
  and change-index entries counted apart.
- The durable event and the wake are within five times their floors, or the
  cause is recorded.
