# M6 Many spaces on one server

Milestone 6 of [the implementation plan](README.md). It makes one server
process hold many spaces: reads that join across spaces, rules that fire
across spaces, commits that touch two spaces, and a directory that wakes
parked spaces. It is the last milestone before Gate A.

Workload: "Many spaces" in
[Targets and measurement](../../specs/compiled-row-runtime/01-targets-and-measurement.md#workloads):
a join across two spaces, a rule fired across spaces, and a read of 100
spaces in memory and parked.

Specification:
[Across spaces and servers](../../specs/compiled-row-runtime/12-across-spaces-and-servers.md),
the parts on one server, and
[Server host](../../specs/compiled-row-runtime/11-server-host.md).

Needs: [M5](m5-rows-and-composition.md).

## Why one server comes before two

Most reads across spaces in the product are between spaces on one server: a
Home reads its pieces, and a room reads its members' profiles. On one server
those reads need no network, no lease, and no mirror. Doing them first shows
what the cost is when only the design is in the way, and gives two servers a
figure to be compared with.

## Work packages

M6.1 comes first. M6.2 to M6.5 own different modules and run at the same
time. M6.6 needs all of them.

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

### M6.3 Rules across spaces, and two commits

- [ ] **Goal.** A rule's trigger may be a change in another space. A handler
      or rule that writes two spaces commits them by the two-commit path.
- **Read first.** Across spaces and servers: "Two commits".
  [Queries, views, and rules](../../specs/compiled-row-runtime/07-queries-views-and-rules.md):
  "Rules". Labels and policy: LABEL-56.
- **Files owned.** The rule scheduler in `runtime/core/exec/` and the
  two-commit module in `runtime/core/store/`.
- **Rules.** A rule fired by a commit is not delayed to a frame tick. A
  rule's event carries its trigger's label only once the ruling on that row
  of
  [Rulings needed](../../specs/compiled-row-runtime/08-labels-and-policy.md#rulings-needed)
  is in. Until then a rule across spaces runs only where the trigger's
  label already flows to everything the rule writes, checked statically.

Configured public rules keep source order within each destination. The
dispatcher seeks the oldest pending ingress position across that
destination's operation digests. An unavailable destination backs off
independently, so another destination can commit and acknowledge its own
events. The local fixture locks the first destination's writer, delivers two
events to the second, then removes the blocked route and records refusals
without touching that destination's inbox.

### M6.4 The directory, and waking

- [ ] **Goal.** The server keeps a directory of its spaces with, for each
      parked space, what is needed to decide whether to wake it: its due
      rules and its subscriptions from other spaces. A read of 100 parked
      spaces wakes them concurrently.
- **Read first.** Server host: "The directory", "The process".
- **Files owned.** `runtime/core/server/src/directory/`.
- **Tests.** A parked space with a due rule is woken at its time. A parked
  space with nothing due holds no memory and no open file, by measurement.
  The directory's memory per parked space is reported.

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

The native full-fuel rehearsal installs an ordinary authored handler in
one of 93 disposable spaces. Its two numeric folds share the event's
131,072-unit allowance. Each fold reads 4,096 warmed Integer rows. At
20 fuel units per row, both folds would require 163,840 units. A smaller
control commits the handler's marker write. The full input produces a
durable `fuel_exhausted` outcome and leaves that marker unchanged.

Six uninterrupted HTTP producers keep the overloaded space active
during two measured phases. Four probe workers visit every neighboring
space in a seeded random order each round. The two idle phases bracket
the two busy phases. Each of the 92 already-warmed neighbors has its
own p95 in each posture and a provisional 10× ratio guard. The fixture
checks the latest receipt in every neighbor after killing the host.
The local operator socket installs the patterned handler, and
ordinary synthetic writer sessions send every event.

In one macOS arm64 release run, all 92 neighbors completed 24 samples
per posture and the busy space recorded 3,022 fuel faults. Each busy
round overlapped at least 110 faults. Pooled durable-event p95 was
93.05 ms idle and 87.91 ms busy. The largest per-neighbor p95 ratio
was 1.42× (71.93 ms to 102.23 ms). OS threads numbered 20 with only the
busy store open, 24 after warmup, and 25 after the measurement. The
per-neighbor ratio is the fairness comparison. The local absolute
figures include HTTP and SQLite synchronization.

Run `python3 -B server/tests/full_fuel_fairness.py
target/release/commonfabric-row-server` from `runtime/core` after building
the host and release Wasm assets. The command emits both controls and
all per-neighbor results as JSON.

The older `space_fairness.py` fixture exercises ordinary write
contention. This rehearsal exercises the numeric-fold fuel allowance
through the real public-handler path. A shared metering budget across
all expression families, the reference-machine figures, and device
durability qualification remain open.

### M6.6 The figures, and Gate A's record

- [ ] **Goal.** The server targets across spaces are reported beside floors
      and controls, and one record states every target of
      [the gate](../../specs/compiled-row-runtime/01-targets-and-measurement.md#the-gate)
      apart from those across servers.
- **Role.** One implementer for the benchmarks, the measurer for the
  record.
- **Rules.** The record is the results script's table at one commit on the
  reference machine. It states for each row: the target, the figure at
  median and at the 95th percentile, the floor, the control, the counts at
  three sizes, and what the figure does not exercise. The measurer also
  runs the matched comparison of TGT-41: the implementer adds to
  `runtime/core/workloads/` an arrangement of each workload's rows as one
  encoded document per entity, with no index beyond the identifier, behind
  the same store interface. The record states both arrangements' figures
  for each target (T-TGT-13). Gate A is not decided without them.

## Gate A

- Every test of M3.1, M4.1, M5.1, and M6.1 passes in both builds.
- Every target holds on hand-written plans, apart from the targets across
  servers, or the record says which do not and by how much.
- No count grows with unrelated history.
- The owner reads the record and decides whether the work continues,
  whether a target changes, or whether a part of the design changes. The
  decision is written into the record.
