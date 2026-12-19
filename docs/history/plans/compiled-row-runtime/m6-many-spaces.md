---
status: historical
created: 2026-12-09
archived: 2026-12-19
reason: "Implementation plan for the compiled row runtime at cutover."
---

# M6 Many spaces on one server

Milestone 6 of [the implementation plan](README.md). It makes one server
process hold many spaces: reads that join across spaces, rules that fire
across spaces, commits that touch two spaces, and a directory that wakes
parked spaces. It is the last milestone before Gate A.

Workload: "Many spaces" in
[Targets and measurement](../../../specs/compiled-row-runtime/01-targets-and-measurement.md#workloads):
a join across two spaces, a rule fired across spaces, and a read of 100
spaces in memory and parked.

Specification:
[Across spaces and servers](../../../specs/compiled-row-runtime/12-across-spaces-and-servers.md),
the parts on one server, and
[Server host](../../../specs/compiled-row-runtime/11-server-host.md).

Needs: [M5](m5-rows-and-composition.md).

## Why one server comes before two

Most reads across spaces in the product are between spaces on one server: a
Home reads its pieces, and a room reads its members' profiles. On one server
those reads need no network, no lease, and no mirror. Doing them first shows
what the cost is when only the design is in the way, and gives two servers a
figure to be compared with.

## Work packages

M6.1 comes first. M6.2 to M6.5 own different modules and run at the same
time. M6.7 needs M6.2. M6.6 needs all of them and [C.8](contracts-lane.md)
(building on direct-principal sessions and local outcome handling from C.2
and C.7 to supply the member relation, `SPACE-25` `grant`/`revoke`/`delete`
evidence, and the 10,000-member `T-LABEL-43` wave cases).

### M6.1 Tests across spaces

- [ ] **Goal.** The tests for reads, rules, and commits across spaces exist
      and fail against M5's engine.
- **Role.** Tester.
- **Files owned.** `runtime/core/tests/across_spaces/`.
- **Tests to write.**
  - A read through a binding into another space equals a direct read of
    that space at the same position, for each viewer class.
  - A refusal in the source reaches the reader as a refusal. A source that
    does not exist reaches it as unavailable, the result XSPACE-1 names.
    Neither reads as empty.
  - A binding between two patterns with separate locks matches fields by
    exported name and type and stores the match (DATA-34). A source whose
    field order differs gives the same result, and a field renamed with a
    recorded former name stays bound. Each of these refuses the binding
    when it is made: a field of another type, a field the reader requires
    that the source may leave without a value, and a reader that reads a
    row set strictly from a source that exports it as one that may skip
    withheld rows.
  - A bound query with parameters reads, in the source, a number of rows
    proportional to its matches.
  - Per-field integrity and provenance of a row are the same after it is
    read from another space as when read in its own.
  - A grant revoked in the source refuses the next read from the other
    space.
  - A rule in one space fired by a commit in another runs once per
    triggering change, under the rule's principal, within its budget.
  - The two commits of a rule across spaces, A's batch and then B's, with
    a crash at each step: B's batch is never durable before A's, and
    nothing of a batch is released to a session, a sink, or another space
    before it is durable (XSPACE-12). A crash after A's sync and before
    B's leaves A's batch, and after recovery B runs the event once
    (XSPACE-13). No batch reads state of another space that is not
    durable (XSPACE-14).
  - The recomputation test holds for a view that joins two spaces, across
    a park and a wake of either.
- **Done when.** Each fails for the reason it states.

### M6.2 Reads across spaces

- [ ] **Goal.** A view in one space reads a view or a query of another
      space on the same server at a stated position, with the source's
      checks applied in the source and its labels translated through the
      dictionaries.
- **Read first.** Across spaces and servers: "Reads across spaces",
  "Contracts at binding", "Labels across a boundary", "Pushdown".
- **Files owned.** `runtime/core/exec/src/across/`.
- **Rules.** The contract is checked when the binding is made. Parameters
  and requested fields are sent to the source. Identifiers of one space's
  dictionary are never compared with another's.
- **Tests.** T-XSPACE-16's derived-read and stored-reference cases,
  T-XSPACE-17's derived-read cases, and T-LABEL-43's cross-space
  point-lookup and grant-revocation cases (with [C.8](contracts-lane.md)
  completing its 10,000-member `~space/grant` and `~space/revoke` wave cases
  before M6.6).

### M6.3 Rules across spaces, and two commits

- [ ] **Goal.** A rule's trigger may be a change in another space. A handler
      or rule that writes two spaces commits them by the two-commit path.
- **Read first.** Across spaces and servers: "Two commits".
  [Queries, views, and rules](../../../specs/compiled-row-runtime/07-queries-views-and-rules.md):
  "Rules". Labels and policy: LABEL-56.
- **Files owned.** The rule scheduler in `runtime/core/exec/` and the
  two-commit module in `runtime/core/store/`.
- **Rules.** A rule fired by a commit is not delayed to a frame tick. A
  rule's event carries its trigger's label, as the owner has ruled
  ([Rulings needed](../../../specs/compiled-row-runtime/08-labels-and-policy.md#rulings-needed)).

### M6.4 The directory, and waking

- [ ] **Goal.** The server keeps a directory of its spaces with, for each
      parked space, what is needed to decide whether to wake it: its due
      rules and its subscriptions from other spaces. A read of 100 parked
      spaces wakes them concurrently.
- **Read first.** Server host: "The directory", "The process".
- **Files owned.** `runtime/core/server/src/directory/`.
- **Tests.** A parked space with a due rule is woken at its time. A parked
  space with nothing due holds no memory and no open file, by measurement.
  The directory's memory per parked space is reported. T-SERVER-14's
  directory-generation and restore cases, T-STORE-31's read-only wake and
  watermark cases, T-XSPACE-17's parked catch-up and wake cases, and
  T-SERVER-18's wake-policy and cold-chain telemetry cases.

### M6.5 Threads and fairness

- [ ] **Goal.** A space with queued work is one entry on a shared run
      queue, and any space worker may take it. A flag on the space keeps two
      workers from running it together, and no thread is dedicated to a
      space (SERVER-1). One turn of a space is one batch, after which the
      space goes to the back of the queue only if it has more work
      (SERVER-2). Reads run on other
      threads against a durable root. One busy space does not delay
      another's commits beyond a stated bound.
- **Read first.** Server host: "The process", "The sequencer's queue",
  "Faults".
- **Files owned.** `runtime/core/server/src/runtime/`.
- **Tests.** T-SERVER-2: with 93 spaces open, one space is sent events
  whose handlers use their whole fuel, without pause, and the 95th
  percentile of a durable event in each other space stays within a stated
  multiple of its value with the busy space idle. The test's second case,
  with one space running a migration, needs
  [M11](m11-lifecycle-and-rewrite.md) and is run there. A count shows that
  the number of space workers does not grow with the number of open spaces.
  A fault in one space's handler leaves every other space serving.
  T-SERVER-18's topological wave scheduling and background catch-up
  fairness cases.

### M6.7 Root instances, home spaces, and wishes

- [ ] **Goal.** An input that states a wish reads a named export of the
      root instance of its space or of a person's home space.
- **Needs.** M6.2.
- **Read first.** Data model: "Root instances, home spaces, and wishes".
  Pattern language: LANG-113 to LANG-115. Compiler and plan: PLAN-99.
  Core execution: CORE-109. Server host: SERVER-56. Client and
  rendering: CLIENT-88. Labels and policy: LABEL-98 and the two ruled
  rows on wishes.
- **Files owned.** `runtime/core/exec/src/wish/`.
- **Rules.** A wish releases no label, and no release of a home's label
  is built (LABEL-98). The host's sources name no export (T-SERVER-11).
  Until the compiler lowers `Wish`, the tests state wishes in
  hand-written plans.
- **Tests.** T-DATA-24 and T-LABEL-33, written first, the second case of
  T-SERVER-11, T-XSPACE-16's dynamic-wish cases, and T-VIEW-28's unified
  wish and link cases.

### M6.6 The figures, and Gate A's record

- [ ] **Goal.** The server targets across spaces (including multi-hop waves,
      revocation waves, cold catch-up, viewer-class memory, and zero parked
      derived-export wakes of T-TGT-15) are reported beside floors and
      controls, and one record states every target of
      [the gate](../../../specs/compiled-row-runtime/01-targets-and-measurement.md#the-gate)
      apart from those across servers, the large-store targets, and M8's
      signed-interaction and speculative-burst targets.
- **Role.** One implementer for the benchmarks, the measurer for the
  record.
- **Rules.** The record is the results script's table at one commit on the
  reference machine. It states for each timed latency row: the target, the
  figure at median and at the 95th percentile, the floor, the control, the
  counts at three sizes, and what the figure does not exercise; for the
  viewer-class memory bound, the single arena and resident figures beside
  floor F42 (TGT-18); and for the zero-parked-wake count bound, the exact
  foreground wake, page-read, and write counts with `background_catchup =
  measure-only` (which have no floor; SERVER-63's optional idle-sweep page
  reads and syncs are counted and reported apart). The measurer also
  runs the matched comparison of TGT-41: the implementer adds to
  `runtime/core/workloads/` an arrangement of each workload's rows as one
  encoded document per entity, with no index beyond the identifier, behind
  the same store interface. The record states both arrangements' figures
  for each target (T-TGT-13). Gate A is not decided without them.

## Gate A

- Every test of M3.1, M4.1, M5.1, and M6.1 passes in both builds.
- The recomputing evaluator and the incremental one agree on every
  workload, the paired-worlds test finds no observation that differs, a
  batch agrees with its events committed one at a time, and the native
  build and the WebAssembly build give the same observations for every
  workload, compared with each other and not only each against its own
  tests.
- Every target holds at median and at the 95th percentile on hand-written
  plans, apart from the targets across servers ([M10](m10-two-servers.md)),
  the large-store targets ([the large-store lane](large-store-lane.md)), and
  the signed-interaction and speculative-burst targets ([M8](m8-client.md)).
  A target that does not hold is a missed gate: the record says which and
  by how much, and the owner decides what follows.
- For every read target, the read after a write and another viewer's
  first read hold it as the repeated read does.
- For every target decided at Gate A, each figure holds as unrelated
  history grows by a factor of ten and of one hundred with the visible
  window fixed, and no count for those operations grows with unrelated
  history (TGT-21; D52's signed-interaction and burst count and scaling
  checks run at M8's gate).
- The workload patterns are written in the language by
  [L.1](language-lane.md) with nothing encoded around it.
- The owner reads the record and decides whether the work continues,
  whether a target changes, or whether a part of the design changes. The
  decision is written into the record.
