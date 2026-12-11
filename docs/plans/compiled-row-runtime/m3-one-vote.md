# M3 One vote, end to end

Milestone 3 of [the implementation plan](README.md). It is the first slice
that runs from a gesture in one browser to a result on three screens. It
uses a plan written by hand in the function representation, so no compiler
is involved. Everything a production path needs is on: labels, access
control, durable commits, and the real transport.

Workload: "One vote" in
[Targets and measurement](../../specs/compiled-row-runtime/01-targets-and-measurement.md#workloads):
a cast and a recast in Lunch Poll at ten voters and ten options, with the
tally and its labels, and three viewers in browsers.

Needs: [M1](m1-core-foundations.md) and [M2](m2-store-and-commit.md).

## Why this slice

It is the smallest workload that exercises every layer once: a handler that
finds before it writes, a statement per voter, a grouped count, a sort with
a window, a value that differs per viewer, a label check at commit and at
delivery, a delta to three subscribers, and a prediction on the author's own
screen. A defect in any layer shows here, at a size where it can be found.

## Order

1. M3.1 is written first, by a tester, from the specification alone.
2. M3.2 to M3.7 own different files and run at the same time against the
   entry points that M1 fixed.
3. The coordinator integrates and runs M3.1's tests until they pass.
4. M3.8 takes the figures.
5. Nothing in M4 starts before the gate holds.

## Work packages

### M3.1 The meaning tests for the slice

- [ ] **Goal.** The tests that say what a correct vote is exist before the
      code that passes them.
- **Read first.**
  [Verification](../../specs/compiled-row-runtime/14-verification.md);
  [Labels and policy](../../specs/compiled-row-runtime/08-labels-and-policy.md):
  T-LABEL-1, T-LABEL-3, T-LABEL-10;
  [Data model](../../specs/compiled-row-runtime/05-data-model.md): T-DATA-2.
- **Role.** Tester. It does not read the implementation.
- **Files owned.** `runtime/core/workloads/lunch_poll/tests/`.
- **Tests to write.**
  - Paired worlds for the vote handler: one variant returns early on a
    comparison with a field the caller may not read, one assigns in only one
    arm of such a branch, one asserts on it, and one uses fuel that depends
    on it. Each pair of states differs only in that field, and the caller's
    observations are compared.
  - Recomputation: after every event of a generated sequence (cast, recast,
    withdraw, a voter joining, a voter leaving, a revoked grant, a restart,
    a second viewer subscribing), the tally, its order, its labels, and each
    viewer's own mark equal what the recomputing evaluator gives.
  - A batch of 100 votes gives the same rows, labels, refusals, and outcomes
    as the same votes committed one at a time.
  - Restart: after closing and reopening the database, a new vote by the
    same voter on another option creates a second row and leaves the first.
    A redelivered vote returns its recorded outcome and writes nothing.
  - Who may act: a person who has not joined the poll cannot vote, in the
    handler and in the view, as the original pattern's tests require.
  - A request that names another principal in its body is run as the
    session's principal or refused.
  - Two browsers: a vote in one appears in the other without a refresh.
- **Done when.** Every test fails against an empty implementation for the
  reason it states.

The public HTTP rehearsal forks two disposable stores from one stopped
checkpoint with ten joined writers and one read-only observer. It fixes the
published civil date in the poll's configured zone. A generated run compares
each accepted ballot's snapshot, delta, and revision with the corresponding
point in a run that interleaves exact retries. An independent recomputation
checks the shared tally order and each viewer's marks. The read-only observer
has no prediction input. A scoped retry keeps its recorded outcome across
reopen and produces neither a new batch nor a new delivery revision. The
rehearsal checks that the public envelopes carry no execution fuel field.
Protected-input and timing comparisons require separate evidence.

### M3.2 The plan, by hand

- [ ] **Goal.** Lunch Poll's relations, its vote handler, its tally, its
      window, and each viewer's own mark, written as a plan in the function
      representation, with label derivations.
- **Read first.**
  [Compiler and plan](../../specs/compiled-row-runtime/03-compiler-and-plan.md):
  the plan's sections and the function representation.
  [Pattern language](../../specs/compiled-row-runtime/02-pattern-language.md):
  the bakery example, which has the same shape.
- **Files owned.** `runtime/core/workloads/lunch_poll/plan/`.
- **Rules.** The plan is what a compiler would emit for the source in
  [the language lane](language-lane.md)'s L.1, and nothing more specific. A
  vote is a statement whose identity the system mints. The handler finds the
  voter's statement before it writes.
- **Tests.** The plan passes the plan verifier.
- **Done when.** The reference interpreter runs the handler and the views on
  M3.1's sequences.

### M3.3 The recomputing evaluator

- [ ] **Goal.** The executor evaluates the operators this plan uses from
      current rows, keeping nothing: scan, filter, lookup by reference,
      group and count, sort with a window, and a lookup per viewer.
- **Read first.**
  [Queries, views, and rules](../../specs/compiled-row-runtime/07-queries-views-and-rules.md):
  operators, the recomputing evaluator, sharing across viewers.
- **Files owned.** The operator modules of `runtime/core/exec/`.
- **Out of scope.** Any incremental form, any cache, any kept state.
- **Tests.** Differential against the reference interpreter on generated
  rows.
- **Done when.** M3.1's recomputation tests pass with the reference
  interpreter of M1.4, run over the rows each viewer may read, as the
  expected side and this evaluator as the other, and its counts of rows
  read are instrumented outside it. A copy of this evaluator with a wrong
  count, and one that picks the other of two tied winners, each fail those
  tests.

### M3.4 Labels in the slice

- [ ] **Goal.** The commit check, the delivery check, and the branch label
      in the executor, for the labels this workload has.
- **Read first.** Labels and policy: where checks run, labels inside a
  function, observations, row-set reads, the acting principal.
- **Files owned.** `runtime/core/kernel/` additions, under the
  correspondence gate, and the check sites in `runtime/core/exec/`.
- **Rules.** Each kernel function is written from the specification's
  pseudocode. A pull request here says which class of change it is under
  the correspondence procedure. Nothing that needs a ruling is built.
- **Tests.** T-LABEL-1 for this workload, T-LABEL-2, T-LABEL-3, T-LABEL-10,
  T-LABEL-15.
- **Done when.** M3.1's paired-worlds tests pass in the reference
  interpreter and in the executor.

The pure scalar slice compiles verified canonical functions into a
control-flow tape. It supports constants, typed conditional arms, yields,
early returns, and assertion faults. It keeps the branch label across
joins and labels fuel with every argument the run reads. Delivery takes
an access context from a trusted host and applies the pinned
`canAccess` decision. Inaccessible results and faults produce the same
refusal. Inaccessible fuel is withheld.

The vote gate fixture varies one owner-only eligibility input. Native
and Wasm tests compare complete labeled results, faults, and fuel with
the separate reference interpreter, and compare viewer-visible results
with explicit expectations. They cover early return, a field carried
unchanged through an untaken assignment, assertion, unequal fuel use,
and fuel exhaustion. Removing the branch join makes the comparison fail.
An opt-in private operator install wires the tape to a named Boolean
field. The artifact's `observation` declaration names its relation,
field, write verb, argument, projection, canonical scalar module bytes,
and entry. The published plan digest covers both the relational plan and this declaration. The host verifies the exact Boolean write and safe fallback
projection, then compiles the artifact's module. The operator supplies an
existing writer with the `observationOwner` install option. The host
durably declares an owner-only field policy and checks flow into it
before admitting the writer's direct Boolean assignment. The row and
revision use the normal private partition. The owner can read the
evaluation of the stored field. Other viewers see the same withheld view
and revision zero for absent, true, and false ballots.

The native test installs the authored sample with its hand-authored
`labeled-vote.observation.json` declaration, commits real casts, and
compares complete views, first-screen reads, and both change and view
streams. It checks label resolution and exact retry after a process kill.
It also installs the same artifact under a different workload name with
a different owner and a literal-false module. A stored true value then
produces a visible false result for that owner alone. Missing owner
bindings, invalid bytes, missing entries, mismatched field names, and
unauthorized writes are refused.

This qualification covers one Boolean field and owner per installed
observation. General labeled row inputs, protected tallies,
integrity-bearing writes, history and restore qualification, multi-voter
policy, and timing noninterference remain open.

The confidentiality joins and access decisions reuse the pinned
`joinConfidentiality` and `canAccess` kernels. The tape and delivery
adapter implement CORE-54, CORE-58, CORE-59, and LABEL-29 through
LABEL-34 without extending the CFC policy vocabulary.

### M3.5 Subscriptions and deltas

- [ ] **Goal.** A viewer subscribes to the tally window and to its own mark,
      receives rows once, and then receives changes to the output, released
      on a frame tick.
- **Read first.** Queries, views, and rules: demand, output deltas. Labels
  and policy: LABEL-54.
  [Client and rendering](../../specs/compiled-row-runtime/09-client-and-rendering.md):
  the protocol.
- **Files owned.** The subscription module of `runtime/core/exec/` and the
  delta encoding in `runtime/core/abi/`.
- **Rules.** At this milestone a delta is computed by recomputing the view
  and comparing it with what the subscriber holds. That is correct and its
  cost is counted. An incremental form comes in [M4](m4-views-and-demand.md)
  if a count requires it.
- **Tests.** A subscriber that applies every delta holds exactly what a
  fresh read returns, after each event of M3.1's sequences. Viewers of one
  viewer class, as VIEW-52 defines it, share one computation of the tally
  window. A viewer's own mark is a query with the viewer as its parameter
  (VIEW-61), read from that viewer's rows, and is shared with nobody: two
  viewers of one viewer class who cast different marks each receive their
  own mark and never the other's.
- **Done when.** Three subscribers converge after every event.

### M3.6 A minimal server host

- [ ] **Goal.** A server process that accepts authenticated sessions over a
      socket, serves one space, runs its sequencer on one thread, and passes
      events, reads, and subscriptions to the core.
- **Read first.**
  [Server host](../../specs/compiled-row-runtime/11-server-host.md):
  transport, sessions, the sequencer's queue.
- **Files owned.** `runtime/core/server/`.
- **Rules.** The acting principal is the session's. The host holds no
  meaning: it parses no row and evaluates no function.
- **Tests.** A session with a bad signature is refused. One hundred events
  queued together commit as one batch with one sync, counted at the store's
  binding.
- **Done when.** M3.1's tests run through the socket.

### M3.7 A minimal browser host

- [ ] **Goal.** A page loads the WebAssembly build in a worker, opens a
      session, subscribes, applies deltas to elements through one
      hand-written template for the poll, and turns a click into an event
      that it also applies locally.
- **Read first.** Client and rendering: the browser host, pending events,
  templates and holes.
- **Files owned.** `runtime/row-client/`.
- **Rules.** The local application runs the same handler plan in the core.
  When the server's outcome arrives, the pending event is dropped and the
  view is recomputed from authoritative rows. A refused event is undone on
  screen.
- **Tests.** The author's screen shows the vote within one frame. A refused
  vote disappears. The WebAssembly build's size is reported.
- **Done when.** M3.1's two-browser test passes.

### M3.8 The slice's figures

- [ ] **Goal.** The results script reports the four shared-edit targets in
      three browsers through the 50 ms proxy, and the server rows "one
      event", "the same, through the durable commit", and "a burst of 100",
      each beside its floor and its control, with counts.
- **Read first.** Targets and measurement: how a figure is taken.
  [How to execute this plan](execution.md#figures).
- **Role.** One implementer adds the benchmarks to the results script. The
  measurer runs it on the reference machine and writes the record.
- **Rules.** The burst is two measurements. The server row is taken in one
  process with no client, from the core's ingress to the last durable
  outcome, as TGT-2 defines it, and is compared with the server target.
  The browser row runs the same burst through the proxy to the last
  browser showing the correct winner, and is compared with a control that
  ends at the same place. A server that meets its target does not fail on
  transport or drawing.

## Gate

- Every test of M3.1 passes, in the native build and in the WebAssembly
  build.
- The four shared-edit targets hold at median and at the 95th percentile.
- The three server rows hold, and their counts hold at 100, 1,000, and
  10,000 rows of unrelated history.
- For a vote committed alone, rows written to relation tables equal the
  handler's own writes, and beside them the commit writes the one log
  record of its batch and the vote's `events` row, with index and
  change-index entries counted apart. For a burst, the count is taken for
  the batch as a whole (T-STORE-2).
- No figure is more than five times its floor, or the cause is recorded.
- The record states what the slice does not exercise: no compiler, one
  space, one server, one hand-written template.
